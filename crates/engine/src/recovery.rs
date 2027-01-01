//! Autosave and crash recovery.
//!
//! Each open design keeps its own recovery entry in the recovery folder: `<id>.sc` (the design
//! as of the last autosave), `<id>.json` (its file path, name and time) and `<id>.lock`, which
//! the app holds locked while it runs. Autosaves are written atomically, only when the design
//! has unsaved changes it hasn't written yet; a design with nothing unsaved has no entry. An
//! entry whose lock nobody holds belongs to an app that crashed (or closed with unsaved changes):
//! the next launch offers to recover it.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use solidcraft_doc::{Document, drawing};
use solidcraft_io::design_lock::FileStamp;

use crate::forms_prototype::draft::{self, Draft};
use crate::{EngineError, Result, Session};

/// The working folder of the app's Assistant: an empty folder of SolidCraft's own, so an agent's
/// own file tools (where it has them) see nothing of the user's.
pub fn assistant_dir() -> PathBuf {
    data_dir().map(|d| d.join("agent-chat").join("work")).unwrap_or_else(|| solidcraft_io::vfs::temp_dir().join("solidcraft-agent-chat"))
}

/// The folders an agent was given, those the program adds itself first ([`assistant_dir`], given with
/// every message of the Assistant, and the recovery and scratch folders, which MCP servers up to
/// 0.75 sent along with the named ones) and those a person named second: only a named one opens the
/// network share it is on (`vfs::PathScope::of_agent`).
pub fn own_and_named(given: impl IntoIterator<Item = PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let own: Vec<PathBuf> = std::iter::once(assistant_dir()).chain(default_dir()).collect();
    own_apart(&own, &solidcraft_io::vfs::temp_dir(), given)
}

/// How the name of an MCP server's scratch folder starts, in the system's temporary folder.
pub const SCRATCH_PREFIX: &str = "solidcraft-mcp-";

/// Whether an MCP server makes scratch folders of this name: the prefix, its process id and a number
/// in hexadecimal. A folder somebody else named with the prefix is theirs.
fn is_scratch_name(name: &str) -> bool {
    let all = |s: &str, digit: fn(char) -> bool| !s.is_empty() && s.chars().all(digit);
    name.strip_prefix(SCRATCH_PREFIX)
        .and_then(|rest| rest.split_once('-'))
        .is_some_and(|(pid, n)| all(pid, |c| c.is_ascii_digit()) && all(n, |c| matches!(c, '0'..='9' | 'a'..='f')))
}

fn own_apart(own: &[PathBuf], temp: &Path, given: impl IntoIterator<Item = PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    // A bridge sends them resolved.
    let resolved = |p: &Path| std::fs::canonicalize(p).ok();
    let known: Vec<PathBuf> = own.iter().filter_map(|p| resolved(p)).collect();
    let temp = resolved(temp);
    let scratch =
        |p: &Path| p.file_name().is_some_and(|n| is_scratch_name(&n.to_string_lossy())) && temp.is_some() && p.parent().and_then(resolved) == temp;
    given.into_iter().partition(|p| own.contains(p) || resolved(p).is_some_and(|r| known.contains(&r) || scratch(&r)))
}

/// The recovery folder: `SOLIDCRAFT_RECOVERY_DIR`, else the platform's per-user data folder.
/// Spelled with long names (`vfs::long_names`): an agent's commands reach it by this path, and
/// short (8.3) names are refused there.
pub fn default_dir() -> Option<PathBuf> {
    use solidcraft_io::vfs::long_names;
    // Tests never touch the user's real recovery folder.
    if cfg!(test) {
        return Some(solidcraft_io::vfs::temp_dir().join(format!("solidcraft-test-recovery-{}", std::process::id())));
    }
    if let Some(d) = solidcraft_geom::env::var_os("RECOVERY_DIR").filter(|d| !d.is_empty()) {
        return Some(long_names(Path::new(&d)));
    }
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    let root = if cfg!(windows) {
        env("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?
    };
    let dir = dir_under(&long_names(&root), cfg!(windows) || cfg!(target_os = "macos"));
    // Compatibility shim (docs/compatibility.md): autosaves made in the Flatpak sandbox under an
    // earlier app id are copied to the new folder on first launch; the old folder is left as it was.
    for old in solidcraft_io::legacy_flatpak_paths(&dir) {
        if let Err(e) = solidcraft_io::adopt_legacy_dir(&dir, &old) {
            log::warn!("recovery: could not copy {} to {}: {e}", old.display(), dir.display());
        }
    }
    Some(dir)
}

/// SolidCraft's per-user data folder (the recovery folder's parent unless
/// `SOLIDCRAFT_RECOVERY_DIR` moves that): `%LOCALAPPDATA%\SolidCraft`,
/// `~/Library/Application Support/SolidCraft`, or `$XDG_DATA_HOME/solidcraft`
/// (`~/.local/share/solidcraft`).
pub fn data_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        Some(env("LOCALAPPDATA")?.join("SolidCraft"))
    } else if cfg!(target_os = "macos") {
        Some(env("HOME")?.join("Library/Application Support/SolidCraft"))
    } else {
        Some(env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))?.join("solidcraft"))
    }
}

/// SolidCraft's per-user cache folder, for files it can make again (Home's pictures, files sent to
/// a slicer): `%LOCALAPPDATA%\SolidCraft`, `~/Library/Caches/SolidCraft`, or
/// `$XDG_CACHE_HOME/solidcraft` (`~/.cache/solidcraft`). Unlike the system's temporary folder, it
/// is still there after a restart.
pub fn cache_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|d| !d.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        Some(env("LOCALAPPDATA")?.join("SolidCraft"))
    } else if cfg!(target_os = "macos") {
        Some(env("HOME")?.join("Library/Caches/SolidCraft"))
    } else {
        Some(env("XDG_CACHE_HOME").or_else(|| env("HOME").map(|h| h.join(".cache")))?.join("solidcraft"))
    }
}

/// The recovery folder under the per-user data `root`. Windows and macOS name the app's folder
/// in title case, other systems in lower case.
fn dir_under(root: &Path, title_case: bool) -> PathBuf {
    root.join(if title_case { "SolidCraft" } else { "solidcraft" }).join("recovery")
}

/// What an entry's `<id>.json` holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    /// The design's file, if it had one.
    pub path: Option<String>,
    pub name: String,
    /// When it was autosaved (seconds since 1970).
    pub saved_at: u64,
    pub features: usize,
}

/// How the design may be saved over its file, kept beside the entry in `<id>.json`: the file as
/// the app last read or wrote it, and whether it opened it read-only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Saving {
    #[serde(default)]
    pub(crate) disk: Option<FileStamp>,
    #[serde(default)]
    pub(crate) read_only: bool,
    /// The design was renamed since that file was read or written, so it no longer goes by the
    /// file's name ([`Session::save_as_name`]).
    #[serde(default)]
    pub(crate) renamed: bool,
    /// `read_only` is set only because the file was read-only on disk. A copy an earlier release
    /// wrote does not say so, and its design stays read-only.
    #[serde(default)]
    pub(crate) read_only_on_disk: bool,
}

/// `<id>.json` as written.
#[derive(Serialize)]
struct Written<'a> {
    #[serde(flatten)]
    entry: &'a Entry,
    saving: Saving,
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Recovery metadata is small; a damaged or hostile entry must not exhaust memory.
const MAX_ENTRY_BYTES: usize = 1 << 20;

/// Read only bounded, regular-file metadata. The second type check and bounded read
/// also protect against files changed while the recovery folder is being scanned.
fn read_entry(path: &Path) -> Option<Entry> {
    read_json(path)
}

/// An entry's [`Saving`] (the default for a copy an earlier release wrote).
pub(crate) fn saving(dir: &Path, id: &str) -> Saving {
    #[derive(Deserialize)]
    struct Read {
        #[serde(default)]
        saving: Saving,
    }
    read_json::<Read>(&file(dir, id, "json")).map(|r| r.saving).unwrap_or_default()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_ENTRY_BYTES as u64 {
        return None;
    }
    let file = File::open(path).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_ENTRY_BYTES as u64 + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() > MAX_ENTRY_BYTES {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

/// Which drawings are kept in drawing files of their own, by drawing id.
type DrawingFiles = std::collections::BTreeMap<u64, String>;
const DRAWINGS_EXT: &str = "drawings";
/// Room for every drawing a design may hold (1000), each with a path of the most bytes a drawing
/// file's may have (4096), doubled for JSON escapes.
const MAX_DRAWINGS_BYTES: u64 = 9 << 20;

/// An entry's [`DrawingFiles`]: those of `doc`'s drawings that name a drawing file. Empty when the
/// entry has none, or its list is damaged or too large.
pub(crate) fn drawing_files(dir: &Path, id: &str, doc: &Document) -> DrawingFiles {
    let path = file(dir, id, DRAWINGS_EXT);
    let small = fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_DRAWINGS_BYTES);
    let mut list: DrawingFiles = small.then(|| fs::read(&path).ok()).flatten().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.retain(|id, path| doc.drawing(*id).is_some() && solidcraft_io::is_drawing_path(path));
    list
}

/// An entry's design: `<id>.sc`, or `<id>.solidcraft` for an autosave an earlier release wrote (compatibility shim, docs/compatibility.md).
fn design_file(dir: &Path, id: &str) -> PathBuf {
    solidcraft_io::DESIGN_EXTS.iter().map(|ext| file(dir, id, ext)).find(|p| p.is_file()).unwrap_or_else(|| file(dir, id, solidcraft_io::DESIGN_EXT))
}

fn file(dir: &Path, id: &str, ext: &str) -> PathBuf {
    dir.join(format!("{id}.{ext}"))
}

/// Marker written into SolidCraft's own recovery lock files so startup cleanup never deletes
/// unrelated `.lock` files in a shared or custom recovery folder (#25571).
const LOCK_MARKER: &[u8] = b"solidcraft-recovery-lock\n";

/// Whether `id` matches SolidCraft's own `<unix_secs>-<pid>-<seq>` recovery lock naming.
fn is_recovery_lock_id(id: &str) -> bool {
    let mut parts = id.split('-');
    let Some(ts) = parts.next() else { return false };
    let Some(pid) = parts.next() else { return false };
    let Some(seq) = parts.next() else { return false };
    parts.next().is_none() && [ts, pid, seq].into_iter().all(|part| !part.is_empty() && part.len() <= 20 && part.bytes().all(|b| b.is_ascii_digit()))
}

/// Release a successful probe before returning, even if a starting child inherited the handle.
fn lock_is_available(lock: File) -> bool {
    lock.try_lock().is_ok() && lock.unlock().is_ok()
}

/// Whether `p` is an unheld SolidCraft-owned recovery lock file with no matching `.json` entry.
///
/// Unrecognized `.lock` files (foreign names, unrecognized bytes, or symlinks) are left untouched
/// so pointing `SOLIDCRAFT_RECOVERY_DIR` at a shared folder never deletes another tool's locks
/// (#25571).
fn is_stale_owned_lock(p: &Path) -> bool {
    if p.extension().and_then(|x| x.to_str()) != Some("lock") {
        return false;
    }
    let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    if !is_recovery_lock_id(stem) || p.with_extension("json").exists() {
        return false;
    }
    if !fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_file()) {
        return false;
    }
    let Ok(lock) = File::open(p) else {
        return false;
    };
    if lock.try_lock().is_err() {
        return false;
    }
    let mut buf = Vec::with_capacity(LOCK_MARKER.len() + 1);
    let owned = lock.metadata().is_ok_and(|m| m.is_file() && m.len() == LOCK_MARKER.len() as u64)
        && (&lock).take(LOCK_MARKER.len() as u64 + 1).read_to_end(&mut buf).is_ok()
        && buf == LOCK_MARKER;
    let unlocked = lock.unlock().is_ok();
    owned && unlocked
}

/// Whether a running app still holds entry `id`: it writes its open design there.
pub fn held(dir: &Path, id: &str) -> bool {
    File::open(file(dir, id, "lock")).is_ok_and(|lock| !lock_is_available(lock))
}

/// Entries left by apps that are no longer running, newest first.
pub fn orphans(dir: &Path) -> Vec<Entry> {
    let mut out: Vec<Entry> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                return None;
            }
            let id = p.file_stem().and_then(|s| s.to_str())?;
            let entry = read_entry(&p)?;
            if !valid_id(id) || entry.id != id || !design_file(dir, id).is_file() {
                return None;
            }
            // Held by a running app: not an orphan.
            if held(dir, &entry.id) {
                return None;
            }
            Some(entry)
        })
        .take(1000)
        .collect();
    out.sort_by_key(|e| std::cmp::Reverse(e.saved_at));
    out
}

/// Read an entry's design.
pub fn load(dir: &Path, id: &str) -> Result<(Document, Entry)> {
    let (bytes, entry) = load_package(dir, id)?;
    Ok((solidcraft_io::read_design(&bytes)?, entry))
}

pub(crate) fn load_package(dir: &Path, id: &str) -> Result<(Vec<u8>, Entry)> {
    if !valid_id(id) {
        return Err(EngineError::Other(format!("no recovered design `{id}`")));
    }
    let entry = read_entry(&file(dir, id, "json")).filter(|e| e.id == id).ok_or_else(|| EngineError::Other(format!("no recovered design `{id}`")))?;
    let path = design_file(dir, id);
    let bytes = solidcraft_io::limits::read(&path.to_string_lossy(), solidcraft_io::limits::Kind::Design)
        .map_err(|e| EngineError::Other(format!("recovered design `{id}`: {e}")))?;
    Ok((bytes, entry))
}

/// The independent revision of the accepted Form in this design, for autosave
/// hosts that track document revisions separately.
pub type FormRevision = ([u64; 3], bool);

pub fn form_revision(session: &Session) -> Option<FormRevision> {
    session.forms_prototype.as_ref().map(|form| (draft::revision(form), base_is_dirty(session)))
}

/// Encode one coherent autosave for a host that supplies its own file storage.
pub fn capture_bytes(session: &Session) -> Result<Vec<u8>> {
    capture_bytes_reusing(session, None)
}

/// [`capture_bytes`] copying an unchanged import from `previous`, an earlier autosave, instead of
/// deflating it again. The copy reads back as the same design either way, and any earlier autosave
/// will do: a part is copied only when it holds the same content.
pub fn capture_bytes_reusing(session: &Session, previous: Option<&[u8]>) -> Result<Vec<u8>> {
    let draft = capture_draft(session);
    encode(&session.design(), draft, previous)
}

/// Whether an autosave of this design is worth keeping for the next one to copy from: an import's
/// STEP is the slowest part to deflate, and it rarely changes.
pub fn holds_import(doc: &Document) -> bool {
    doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Import { .. }))
}

/// Write the accepted Form without history for a preview on an isolated host.
pub fn write_form_preview_source(session: &Session, target: impl Write) -> Result<()> {
    let form = session.forms_prototype.as_ref().ok_or_else(|| EngineError::Other("create a Form first".into()))?;
    serde_json::to_writer(target, &Draft::capture_source(form, false)).map_err(|e| EngineError::Other(e.to_string()))
}

fn capture_draft(s: &Session) -> Option<Draft> {
    let form = s.forms_prototype.as_ref()?;
    Some(Draft::capture(form, base_is_dirty(s)))
}

fn base_is_dirty(s: &Session) -> bool {
    s.document_differs() || s.visibility_differs() || s.moved_uncaptured()
}

/// `previous`: the copy this one replaces, whose unchanged import parts are copied as they are
/// stored instead of deflated again; the bytes are the same either way.
fn encode(doc: &Document, draft: Option<Draft>, previous: Option<&[u8]>) -> Result<Vec<u8>> {
    let draft = draft.map(Draft::encode).transpose()?;
    let mut doc = std::borrow::Cow::Borrowed(doc);
    if let Some((kernel, kept)) = solidcraft_doc::kernel_stamp::of_a_copy(&doc) {
        let copy = doc.to_mut();
        (copy.kernel, copy.kept_on_solidcore) = (kernel, kept);
    }
    let doc = &*doc;
    Ok(match previous {
        Some(previous) => solidcraft_io::write_recovery_container_reusing(doc, draft.as_deref(), previous)?,
        None => solidcraft_io::write_recovery_container(doc, draft.as_deref())?,
    })
}

/// Build a complete recovered session before replacing the live one. A damaged
/// editor cannot partially change the document, nor trigger ordinary file Open.
pub fn restore_bytes(bytes: &[u8], path: Option<&str>) -> Result<Session> {
    let (doc, draft) = solidcraft_io::read_recovery_container(bytes)?;
    restore(doc, draft.as_deref(), path)
}

/// Rebuild the isolated session for a Form preview with the same kernel validation setting.
pub fn restore_form_preview(doc: Document, draft: &[u8], validation: crate::kernel::Validation) -> Result<Session> {
    restore_validating(doc, Some(draft), None, validation)
}

/// Attach recovery authoring data after its base timeline has finished opening.
/// The caller keeps the isolated session until both parts have been accepted.
pub fn attach_draft(session: &mut Session, expected: &Document, bytes: &[u8]) -> Result<()> {
    let mut expected = expected.clone();
    // Opening moves saved visibility from the document into Session.
    expected.take_visibility();
    // It also settles which kernel the design runs on, which is no part of what was saved.
    expected.runs_on = session.doc.runs_on.clone();
    if session.doc.as_ref() != &expected || session.active_sketch.is_some() || session.forms_prototype.is_some() {
        return Err(EngineError::Other("the recovered Form's base document changed while opening".into()));
    }
    let (form, base_dirty) = Draft::restore(session, bytes)?;
    session.active_component = form.authoring_component;
    session.active_occurrence_path = form.authoring_path.clone();
    session.forms_prototype = Some(Box::new(form));
    if base_dirty {
        session.mark_unsaved();
    }
    Ok(())
}

pub(crate) fn restore(doc: Document, draft: Option<&[u8]>, path: Option<&str>) -> Result<Session> {
    restore_validating(doc, draft, path, crate::kernel::Validation::default())
}

pub(crate) fn restore_validating(doc: Document, draft: Option<&[u8]>, path: Option<&str>, validation: crate::kernel::Validation) -> Result<Session> {
    restore_draft(Session::opened_at_validating(doc, None, path, validation), draft)
}

/// The design of `session`, just opened, with the Form that was being edited, on the design's kernel.
pub(crate) fn restore_draft(session: Session, draft: Option<&[u8]>) -> Result<Session> {
    let runs_on = session.doc.runs_on.clone();
    runs_on.run(|| restore_draft_there(session, draft))
}

fn restore_draft_there(mut session: Session, draft: Option<&[u8]>) -> Result<Session> {
    let base_dirty = if let Some(bytes) = draft {
        let (form, dirty) = Draft::restore(&session, bytes)?;
        session.active_component = form.authoring_component;
        session.active_occurrence_path = form.authoring_path.clone();
        session.forms_prototype = Some(Box::new(form));
        dirty
    } else {
        true
    };
    if base_dirty {
        session.mark_unsaved();
    }
    Ok(session)
}

/// Why the entry a design was recovered from stays though the design is in `s` now: a running app
/// holds it ([`held`]), so it may have newer work in it that the app would not write again, or a
/// checkpoint is open, and going back to it (a batch that fails) takes the design out of `s` again.
pub fn still_needed(s: &Session, dir: &Path, id: &str) -> Option<&'static str> {
    if held(dir, id) {
        return Some(IN_USE);
    }
    (!s.checkpoints.is_empty()).then_some(CHECKPOINT_OPEN)
}

/// See [`still_needed`].
pub const IN_USE: &str = "a running app still writes it";
/// See [`still_needed`].
pub const CHECKPOINT_OPEN: &str = "a checkpoint is open, and going back to it would take the design out again; \
     doc.recovery_discard deletes the copy once the design is safe";

fn is_entry(dir: &Path, id: &str) -> bool {
    valid_id(id) && read_entry(&file(dir, id, "json")).is_some_and(|e| e.id == id) && design_file(dir, id).is_file()
}
/// Delete an entry. Only a real one: `<id>.json` must describe entry `id` and its design must
/// be there, so a folder and id that merely name someone's `part.sc` delete nothing.
pub fn remove(dir: &Path, id: &str) -> Result<()> {
    if !is_entry(dir, id) {
        return Err(EngineError::Other(format!("no recovered design `{id}`")));
    }
    for ext in ["json", "lock", DRAWINGS_EXT].into_iter().chain(solidcraft_io::DESIGN_EXTS) {
        let _ = fs::remove_file(file(dir, id, ext));
    }
    Ok(())
}

/// The file of the entry `id` that is still there, after [`remove`]: a locked one stays.
pub fn left_of(dir: &Path, id: &str) -> Option<PathBuf> {
    [design_file(dir, id), file(dir, id, "json")].into_iter().find(|path| valid_id(id) && path.is_file())
}

/// A recovery copy to delete, as it was when the design in it was opened or its deletion asked for.
#[derive(Clone, Debug)]
pub(crate) struct Discard {
    dir: PathBuf,
    id: String,
    written: Vec<Option<(u64, std::time::SystemTime)>>,
}

impl Discard {
    /// The entry `id` in `dir` as it is now. As in [`remove`], only a real one.
    pub fn of(dir: &Path, id: &str) -> Result<Self> {
        if !is_entry(dir, id) {
            return Err(EngineError::Other(format!("no recovered design `{id}`")));
        }
        Ok(Self { dir: dir.to_path_buf(), id: id.to_string(), written: Self::written(dir, id) })
    }

    fn written(dir: &Path, id: &str) -> Vec<Option<(u64, std::time::SystemTime)>> {
        let read = |path: PathBuf| fs::metadata(path).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
        vec![read(file(dir, id, "json")), read(design_file(dir, id))]
    }

    pub fn remove(&self) -> Result<()> {
        remove(&self.dir, &self.id)
    }

    /// Delete the copy, unless it holds other work by now. Says so when it is still there after.
    pub fn run(&self) -> Option<String> {
        if !is_entry(&self.dir, &self.id) {
            return None;
        }
        let path = design_file(&self.dir, &self.id);
        if self.written != Self::written(&self.dir, &self.id) {
            return Some(format!("the recovery copy {} was written again since and is kept", path.display()));
        }
        let _ = self.remove();
        left_of(&self.dir, &self.id).map(|path| format!("the recovery copy {} could not be deleted", path.display()))
    }
}

/// One run of the app, as a crash restart names it (`apps/solidcraft/src/watchdog.rs`): its
/// process id and when it started and ended (seconds since 1970). Process ids repeat (every
/// Flatpak start may get the same one), so what a run left is told apart by both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub pid: u32,
    pub from: u64,
    pub to: u64,
}

impl Run {
    /// A moment (seconds since 1970) within the run: from the second it started (`from` is taken
    /// before the start, rounded down) to the second after it ended, for the rounding.
    pub fn covers(&self, secs: u64) -> bool {
        secs >= self.from && secs <= self.to.saturating_add(1)
    }

    /// Whether entry `id` (`<time>-<pid>-<seq>`, [`Autosaver::new`]) was written by this run.
    pub fn wrote(&self, id: &str) -> bool {
        let mut parts = id.split('-');
        let (Some(time), Some(pid), Some(_seq), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return false };
        pid.parse() == Ok(self.pid) && time.parse().is_ok_and(|t| self.covers(t))
    }
}

/// When this process started recording its open designs: part of its record's name, so two runs
/// with the same process id never share one.
fn record_stamp() -> u128 {
    static STAMP: std::sync::OnceLock<u128> = std::sync::OnceLock::new();
    *STAMP.get_or_init(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()))
}

/// What a running app records of its open designs ([`record_open_designs`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenDesigns {
    /// The design files open, in tab order.
    pub files: Vec<String>,
    /// Designs with unsaved changes their recovery copy doesn't hold yet (being written, or
    /// failed): what a crash now would lose.
    pub behind: usize,
    /// Read back ([`open_designs_of`]): recorded files that are no longer there.
    #[serde(skip)]
    pub missing: usize,
}

/// The record of the design files a running app has open, which a restart after a crash reopens
/// (`apps/solidcraft/src/watchdog.rs`). Unsaved changes are in that app's own entries.
fn open_designs_file(dir: &Path) -> PathBuf {
    dir.join(format!("open-designs-{}-{}.json", std::process::id(), record_stamp()))
}

/// Record the design files this app has open and how many copies are behind, replacing its last
/// record. Small; the caller writes it only when it changes.
pub fn record_open_designs(dir: &Path, open: &OpenDesigns) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(open).map_err(std::io::Error::other)?;
    fs::create_dir_all(dir)?;
    solidcraft_io::write_atomic(&open_designs_file(dir), &bytes, false)
}

/// The app is closing normally: its record goes.
pub fn forget_open_designs(dir: &Path) {
    let _ = fs::remove_file(open_designs_file(dir));
}

/// What `run` recorded of its open designs when it died, if it recorded anything: only files that
/// still exist, at most 64. The record stays (a restart that dies too is restored from it again);
/// [`prune_open_designs`] removes it in time.
pub fn open_designs_of(dir: &Path, run: &Run) -> Option<OpenDesigns> {
    let prefix = format!("open-designs-{}-", run.pid);
    // Should more than one match, the newest is the run's.
    let mut found: Option<(u128, OpenDesigns)> = None;
    for e in fs::read_dir(dir).into_iter().flatten().flatten().take(1000) {
        let p = e.path();
        let Some(stamp) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(&prefix)).and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        let Ok(nanos) = stamp.parse::<u128>() else { continue };
        if !run.covers(u64::try_from(nanos / 1_000_000_000).unwrap_or(u64::MAX)) || found.as_ref().is_some_and(|(n, _)| *n >= nanos) {
            continue;
        }
        let read = fs::metadata(&p).ok().filter(|m| m.is_file() && m.len() <= MAX_ENTRY_BYTES as u64).and_then(|_| fs::read(&p).ok());
        let Some(mut open) = read.and_then(|b| serde_json::from_slice::<OpenDesigns>(&b).ok()) else { continue };
        let recorded = open.files.len();
        open.files.retain(|f| f.len() <= 4096 && Path::new(f).is_file());
        open.missing = recorded - open.files.len();
        open.files.truncate(64);
        found = Some((nanos, open));
    }
    found.map(|(_, open)| open)
}

/// Records of apps that ended without closing (killed, crashed) more than a week ago. A running
/// app rewrites its record at least daily, so a live one is never this old.
pub fn prune_open_designs(dir: &Path) {
    let week = Duration::from_secs(7 * 86_400);
    for e in fs::read_dir(dir).into_iter().flatten().flatten().take(1000) {
        let p = e.path();
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if name.starts_with("open-designs-")
            && name.ends_with(".json")
            && e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > week)
        {
            let _ = fs::remove_file(p);
        }
    }
}

/// #5064: marker file in the recovery folder listing the designs a launch is reopening.
const REOPEN_MARKER: &str = "reopening.json";

/// A launch that reopens designs marks them here. The marker is removed as each design
/// finishes opening; one still there at the next launch means the last session died (crashed,
/// hung, or was force-quit) while opening those designs — blindly reopening them would brick
/// the app the same way, so the next launch skips them instead (#5064).
pub fn begin_reopen(dir: &Path, paths: &[String]) {
    if paths.is_empty() || fs::create_dir_all(dir).is_err() {
        return;
    }
    if let Ok(bytes) = serde_json::to_vec(paths) {
        let _ = fs::write(dir.join(REOPEN_MARKER), bytes);
    }
}

/// The designs the previous session was reopening when it died (empty: nothing is stuck).
pub fn stuck_reopen(dir: &Path) -> Vec<String> {
    read_reopen_marker(dir).unwrap_or_default()
}

/// The skip has been said: forget the marker so the launch after the skip reopens normally.
pub fn clear_reopen(dir: &Path) {
    let _ = fs::remove_file(dir.join(REOPEN_MARKER));
}

/// One reopened design finished (opened or failed to): take it off the marker. When the last
/// one is gone the marker goes with it, so a healthy session leaves nothing behind.
pub fn reopen_finished(dir: &Path, path: &str) {
    let Some(mut left) = read_reopen_marker(dir) else { return };
    left.retain(|p| !solidcraft_io::vfs::same_path_text(p, path));
    if left.is_empty() {
        clear_reopen(dir);
    } else if let Ok(bytes) = serde_json::to_vec(&left) {
        let _ = fs::write(dir.join(REOPEN_MARKER), bytes);
    }
}

/// The marker's paths, bounded like every other file read from the folder.
fn read_reopen_marker(dir: &Path) -> Option<Vec<String>> {
    let path = dir.join(REOPEN_MARKER);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ENTRY_BYTES as u64 {
        return None;
    }
    serde_json::from_slice(&fs::read(&path).ok()?).ok()
}

/// One open design's autosaver. Keep it with that design when switching tabs.
pub struct Autosaver {
    pub dir: PathBuf,
    pub id: String,
    /// Autosave this often while there are unsaved changes.
    pub interval: Duration,
    lock: Option<File>,
    /// The design and editor source at the last autosave.
    last: Option<SavedSource>,
    /// The last document comparison against `last`. The window asks again on every frame.
    last_match: Mutex<Option<DocumentMatch>>,
    last_at: Instant,
    has_entry: bool,
    /// The autosave being written on a worker thread: the design and what was hidden as it
    /// started, and the outcome once the thread ends. A large design takes long enough to write
    /// (and longer with its evaluated model) that the window must not wait for it.
    writing: Option<Writing>,
    /// A forced turn that still needs to see the latest design after the current write.
    requested: bool,
}

/// An autosaver going away with a write still running (the app quit without closing it) lets the
/// write end first, so the entry it leaves is whole.
impl Drop for Autosaver {
    fn drop(&mut self) {
        if let Some(w) = self.writing.take() {
            let _ = w.done.recv();
        }
        self.release_lock();
    }
}

/// An autosave a worker thread is writing.
struct Writing {
    source: SavedSource,
    done: std::sync::mpsc::Receiver<Result<Vec<String>>>,
}

#[derive(Clone)]
struct SavedSource {
    doc: Arc<Document>,
    /// [`Session::drawing_files`], kept in `<id>.drawings` beside the entry.
    drawing_files: DrawingFiles,
    visibility: crate::Visibility,
    dimension_values: crate::DimensionValues,
    path: Option<String>,
    linked_bodies: bool,
    form: Option<FormRevision>,
    saving: Saving,
}

impl SavedSource {
    fn matches(&self, s: &Session) -> bool {
        (Arc::ptr_eq(&self.doc, &s.doc) || *self.doc == *s.doc)
            && self.drawing_files == s.drawing_files
            && self.visibility == s.visibility
            && self.path == s.path
            && self.linked_bodies == s.linked_bodies
            && self.form == form_revision(s)
            && self.saving == Saving::of(s)
    }
}

impl Saving {
    fn of(s: &Session) -> Saving {
        Saving { disk: s.disk, read_only: s.read_only, renamed: s.path.is_some() && s.renamed_since_saved(), read_only_on_disk: s.read_only_on_disk }
    }
}

/// A weak handle keeps the allocation's address unique while the answer is cached. An edit
/// through `Arc::make_mut` gets a fresh address, without copying a document held only weakly.
struct DocumentMatch {
    doc: Weak<Document>,
    revision: u64,
    equal: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct WakeAfterWrite<F: FnOnce()>(Option<F>);

#[cfg(not(target_arch = "wasm32"))]
impl<F: FnOnce()> Drop for WakeAfterWrite<F> {
    fn drop(&mut self) {
        if let Some(wake) = self.0.take() {
            wake();
        }
    }
}

#[cfg(test)]
std::thread_local! {
    static DEEP_DOCUMENT_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn documents_match(current: &Document, saved: &Document) -> bool {
    #[cfg(test)]
    DEEP_DOCUMENT_COMPARISONS.set(DEEP_DOCUMENT_COMPARISONS.get() + 1);
    current == saved
}

fn matches_session(s: &Session, doc: &Arc<Document>, visibility: &crate::Visibility) -> bool {
    *visibility == s.visibility && (Arc::ptr_eq(doc, &s.doc) || documents_match(&s.doc, doc))
}

/// What one autosave writes, taken from the session in an instant.
struct Snapshot {
    dir: PathBuf,
    id: String,
    source: SavedSource,
    draft: Option<Draft>,
}

impl Snapshot {
    /// Write the design and its entry (the slow part: serialising and compressing the design).
    /// Returns a line for each drawing left out, as one breaking a rule would keep the copy from
    /// opening ([`drawing::openable`]).
    fn write(self) -> Result<Vec<String>> {
        let io = |e: std::io::Error| EngineError::Other(format!("autosave: {e}"));
        let (doc, left_out) = drawing::openable(&self.source.doc);
        let mut design = crate::as_saved(&doc, &self.source.visibility, &self.source.dimension_values);
        if !self.source.linked_bodies {
            design.to_mut().linked_bodies_left_out = true;
        }
        let path = file(&self.dir, &self.id, solidcraft_io::DESIGN_EXT);
        // The copy this one replaces holds an unchanged import as this writer stores it, so it is
        // read here (on the writer's thread) and its part copied. The first copy has none to read.
        let previous = holds_import(&design).then(|| solidcraft_io::read_container_bytes(&path.to_string_lossy())).flatten();
        let bytes = encode(&design, self.draft, previous.as_deref())?;
        drop(previous);
        solidcraft_io::write_atomic(&path, &bytes, false).map_err(io)?;
        let drawings = file(&self.dir, &self.id, DRAWINGS_EXT);
        if self.source.drawing_files.is_empty() {
            let _ = fs::remove_file(&drawings);
        } else {
            let list = serde_json::to_vec(&self.source.drawing_files).map_err(|e| EngineError::Other(e.to_string()))?;
            solidcraft_io::write_atomic(&drawings, &list, false).map_err(io)?;
        }
        let entry = Entry {
            id: self.id.clone(),
            path: self.source.path,
            name: self.source.doc.name.clone(),
            saved_at: unix_now(),
            features: self.source.doc.features.len(),
        };
        let meta =
            serde_json::to_vec_pretty(&Written { entry: &entry, saving: self.source.saving }).map_err(|e| EngineError::Other(e.to_string()))?;
        solidcraft_io::write_atomic(&file(&self.dir, &self.id, "json"), &meta, false).map_err(io)?;
        Ok(left_out)
    }
}

impl Autosaver {
    fn release_lock(&mut self) {
        // Closing our handle alone leaves the lock held by any copy inherited by a child.
        if let Some(lock) = self.lock.take() {
            let _ = lock.unlock();
        }
    }

    /// Start autosaving into `dir` (created if needed), holding this design's lock.
    pub fn new(dir: &Path, interval: Duration) -> Result<Autosaver> {
        let io = |e: std::io::Error| EngineError::Other(format!("{}: {e}", dir.display()));
        fs::create_dir_all(dir).map_err(io)?;
        // Locks of apps that ended with nothing to recover.
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if is_stale_owned_lock(&p) {
                let _ = fs::remove_file(&p);
            }
        }
        // Unique within the process too: an app started again in the same second (tests that
        // "crash" and restart) must not take over the crashed app's entry.
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("{}-{}-{seq}", unix_now(), std::process::id());
        let mut lock = OpenOptions::new().create(true).truncate(false).write(true).open(file(dir, &id, "lock")).map_err(io)?;
        lock.lock().map_err(io)?;
        lock.set_len(0).and_then(|()| lock.write_all(LOCK_MARKER)).and_then(|()| lock.flush()).map_err(io)?;
        Ok(Autosaver {
            dir: dir.to_path_buf(),
            id,
            interval,
            lock: Some(lock),
            last: None,
            last_match: Mutex::default(),
            last_at: Instant::now(),
            has_entry: false,
            writing: None,
            requested: false,
        })
    }

    /// Autosave now if the design has unsaved changes not written yet (and drop the entry when
    /// nothing is unsaved), waiting for the write. Returns whether it wrote.
    pub fn save(&mut self, s: &Session) -> Result<bool> {
        // A write still running that fails does not stand in for this one, due now.
        let earlier = self.finish(s, true);
        self.requested = false;
        let Some(snapshot) = self.begin(s) else {
            // Nothing more to write. A clean design needs no copy, however the last write ended.
            if s.is_dirty() {
                earlier?;
            }
            return Ok(false);
        };
        self.write(s, snapshot)?;
        Ok(true)
    }

    /// Whether the last autosave holds `s` as it is now, with no write still running: what a
    /// crash now would leave for the next launch to offer. A finished write counts once a
    /// [`Self::tick`] has taken its outcome.
    pub fn caught_up(&self, s: &Session) -> bool {
        self.writing.is_none() && self.last_matches(s)
    }

    fn snapshot(&self, s: &Session) -> Snapshot {
        Snapshot {
            dir: self.dir.clone(),
            id: self.id.clone(),
            source: SavedSource {
                doc: s.doc.clone(),
                drawing_files: s.drawing_files.clone(),
                visibility: s.visibility.clone(),
                dimension_values: s.dimension_values.clone(),
                path: s.path.clone(),
                linked_bodies: s.linked_bodies,
                form: form_revision(s),
                saving: Saving::of(s),
            },
            draft: capture_draft(s),
        }
    }

    fn write(&mut self, s: &Session, snapshot: Snapshot) -> Result<()> {
        let source = snapshot.source.clone();
        self.written(s, source, snapshot.write())
    }

    fn last_matches(&self, s: &Session) -> bool {
        let Some(source) = &self.last else { return false };
        if source.drawing_files != s.drawing_files {
            return false;
        }
        if source.visibility != s.visibility
            || source.path != s.path
            || source.linked_bodies != s.linked_bodies
            || source.form != form_revision(s)
            || source.saving != Saving::of(s)
        {
            return false;
        }
        let doc = &source.doc;
        if Arc::ptr_eq(doc, &s.doc) {
            return true;
        }
        let Ok(mut answer) = self.last_match.lock() else { return documents_match(&s.doc, doc) };
        if let Some(a) = answer.as_ref().filter(|a| a.revision == s.revision && std::ptr::eq(a.doc.as_ptr(), Arc::as_ptr(&s.doc))) {
            return a.equal;
        }
        let equal = documents_match(&s.doc, doc);
        *answer = Some(DocumentMatch { doc: Arc::downgrade(&s.doc), revision: s.revision, equal });
        equal
    }

    /// Whether another tick is needed to collect a write's result or service a queued turn.
    pub fn has_pending_write(&self) -> bool {
        self.writing.is_some() || self.requested
    }

    /// Autosave when the interval has passed, or right away after a big operation. A forced turn
    /// while the worker is busy is carried to the next tick after it finishes. Returns true when
    /// this call started a write.
    pub fn tick(&mut self, s: &Session, big: bool) -> Result<bool> {
        self.tick_with_wake(s, big, || {})
    }

    /// As [`Self::tick`], waking the caller once a worker's write can be collected.
    pub fn tick_with_wake(&mut self, s: &Session, big: bool, wake: impl FnOnce() + Send + 'static) -> Result<bool> {
        if big && self.writing.as_ref().is_some_and(|w| !matches_session(s, &w.source.doc, &w.source.visibility)) {
            self.requested = true;
        }
        // A write still running: nothing new starts until it has ended.
        if !self.finish(s, false)? {
            return Ok(false);
        }
        let due = std::mem::take(&mut self.requested) || big;
        if !due && self.last_at.elapsed() < self.interval {
            return Ok(false);
        }
        let Some(snapshot) = self.begin(s) else { return Ok(false) };
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (tx, rx) = std::sync::mpsc::channel();
            let source = snapshot.source.clone();
            let started = std::thread::Builder::new().name("autosave".into()).spawn(move || {
                // Drop the sender before waking, so even an unwind is visible to the next tick.
                let _wake = WakeAfterWrite(Some(wake));
                let sender = tx;
                let _ = sender.send(snapshot.write());
            });
            match started {
                Ok(_) => {
                    self.writing = Some(Writing { source, done: rx });
                    Ok(true)
                }
                // No thread to write on: write here, as before.
                Err(_) => {
                    self.write(s, self.snapshot(s))?;
                    Ok(true)
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            drop(wake);
            self.write(s, snapshot)?;
            Ok(true)
        }
    }

    /// What the next autosave writes: `None` when there is nothing to write (and, with nothing
    /// unsaved, the entry has been dropped).
    fn begin(&mut self, s: &Session) -> Option<Snapshot> {
        self.last_at = Instant::now();
        if !s.is_dirty() {
            if self.has_entry {
                for ext in ["json", DRAWINGS_EXT].into_iter().chain(solidcraft_io::DESIGN_EXTS) {
                    let _ = fs::remove_file(file(&self.dir, &self.id, ext));
                }
                self.has_entry = false;
            }
            self.last = None;
            self.last_match = Mutex::default();
            // Crash replays start from the saved file (or a new design) from here.
            crate::crash::rebased(s, s.path.as_deref().map(Path::new), false);
            return None;
        }
        if self.last_matches(s) {
            return None;
        }
        Some(self.snapshot(s))
    }

    /// The running write's outcome, once it has one (`wait`: wait for it). True when no write
    /// is running any more.
    fn finish(&mut self, s: &Session, wait: bool) -> Result<bool> {
        let Some(w) = self.writing.take() else { return Ok(true) };
        let outcome = if wait {
            w.done.recv().unwrap_or_else(|_| Err(EngineError::Other("autosave: the writer stopped".into())))
        } else {
            match w.done.try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.writing = Some(w);
                    return Ok(false);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(EngineError::Other("autosave: the writer stopped".into())),
            }
        };
        self.written(s, w.source, outcome)?;
        Ok(true)
    }

    /// A write of this source ended with `outcome`: written, an error still names each drawing
    /// it left out.
    fn written(&mut self, s: &Session, source: SavedSource, outcome: Result<Vec<String>>) -> Result<()> {
        let left_out = outcome?;
        self.has_entry = true;
        // Crash replays start from this autosave from here, unless the design changed while it
        // was written: the journal then keeps the commands since its older start.
        // Crash replay opens a regular design. A recovery-only Form must not be
        // mistaken for a document checkpoint that already includes that editor.
        if source.form.is_none() && source.matches(s) {
            crate::crash::rebased(s, Some(&file(&self.dir, &self.id, solidcraft_io::DESIGN_EXT)), true);
        }
        self.last = Some(source);
        self.last_match = Mutex::default();
        if left_out.is_empty() { Ok(()) } else { Err(EngineError::Other(left_out.join("; "))) }
    }

    /// The user closed this design (saving it or choosing Don't Save): discard only its entry.
    pub fn discard(mut self) {
        // A write still running would recreate the entry, without a lock, after it is removed:
        // the next launch would offer a design the user closed.
        if let Some(w) = self.writing.take() {
            let _ = w.done.recv();
        }
        for ext in ["json", DRAWINGS_EXT].into_iter().chain(solidcraft_io::DESIGN_EXTS) {
            let _ = fs::remove_file(file(&self.dir, &self.id, ext));
        }
        self.release_lock();
        let _ = fs::remove_file(file(&self.dir, &self.id, "lock"));
    }

    /// Closing the app: with nothing unsaved the entry goes; otherwise it stays for the next
    /// launch to offer. The lock is released either way.
    pub fn close(mut self, s: &Session) {
        let _ = self.save(s);
        self.release_lock();
        if !self.has_entry {
            let _ = fs::remove_file(file(&self.dir, &self.id, "lock"));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn autosave_from_a_legacy_folder_is_listed_and_loads() {
        // Autosaves written by earlier releases: `.solidcraft` (before designs were saved as `.sc`).
        for ext in solidcraft_io::LEGACY_DESIGN_EXTS {
            let d = std::env::temp_dir().join(format!("solidcraft-recovery-legacy-{ext}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            let id = "1-2-3";
            let doc = Document::default();
            fs::write(d.join(format!("{id}.{ext}")), solidcraft_io::write_design(&doc).unwrap()).unwrap();
            let entry = Entry { id: id.into(), path: Some(format!("/d/part.{ext}")), name: "part".into(), saved_at: 1, features: 0 };
            fs::write(d.join(format!("{id}.json")), serde_json::to_vec(&entry).unwrap()).unwrap();
            assert_eq!(orphans(&d).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), [id], ".{ext}");
            let (_, loaded) = load(&d, id).unwrap();
            assert_eq!(loaded, entry);
            remove(&d, id).unwrap();
            assert!(orphans(&d).is_empty() && !d.join(format!("{id}.{ext}")).exists(), ".{ext}");
            let _ = fs::remove_dir_all(&d);
        }
    }

    /// The Assistant's working folder comes with every message of the chat, and the bridge gives it
    /// back resolved: it is the app's own either way, and only what a person named is named.
    #[test]
    fn the_assistants_working_folder_is_the_apps_own() {
        let d = dir("assistant-own");
        let (work, jobs) = (d.join("work"), d.join("jobs"));
        for folder in [&work, &jobs] {
            fs::create_dir_all(folder).unwrap();
        }
        let resolved = fs::canonicalize(&work).unwrap();
        let missing = d.join("not there");
        let (own, named) = own_apart(std::slice::from_ref(&work), &d, [jobs.clone(), work.clone(), resolved.clone(), missing.clone()]);
        assert_eq!((own, named), (vec![work.clone(), resolved], vec![jobs.clone(), missing.clone()]));
        // One that is not there yet is told by its name, and is not any other that is missing.
        let (own, named) = own_apart(&[d.join("later")], &d, [missing.clone(), d.join("later")]);
        assert_eq!((own, named), (vec![d.join("later")], vec![missing]));
        // A server's scratch folder is the program's own in the temporary folder, and only there.
        let (scratch, elsewhere) = (d.join("solidcraft-mcp-12-a"), jobs.join("solidcraft-mcp-12-a"));
        for folder in [&scratch, &elsewhere] {
            fs::create_dir_all(folder).unwrap();
        }
        assert_eq!(own_apart(&[], &d, [scratch.clone(), elsewhere.clone()]), (vec![scratch], vec![elsewhere]));
        // One a person named with the same start is theirs: no server makes such a name.
        for theirs in ["solidcraft-mcp-models", "solidcraft-mcp-12", "solidcraft-mcp-12-models", "solidcraft-mcp--a", "solidcraft-mcp-12-"] {
            let folder = d.join(theirs);
            fs::create_dir_all(&folder).unwrap();
            assert_eq!(own_apart(&[], &d, [folder.clone()]), (Vec::new(), vec![folder]), "{theirs}");
        }
        let _ = fs::remove_dir_all(&d);
    }

    /// New autosaves are written as `<id>.sc`.
    #[test]
    fn autosaves_are_written_as_sc() {
        let d = dir("sc-ext");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(a.save(&s).unwrap());
        assert!(d.join(format!("{}.sc", a.id)).is_file());
        assert!(!d.join(format!("{}.solidcraft", a.id)).exists());
        a.discard();
        let _ = fs::remove_dir_all(&d);
    }

    /// A recovered design remembers its file as the crashed app knew it, so Save asks before it
    /// replaces work written to that file since, instead of overwriting it.
    #[test]
    fn a_recovered_design_does_not_overwrite_a_file_written_since() {
        for written_before_recovery in [true, false] {
            let d = dir(&format!("newer-file-{written_before_recovery}"));
            fs::create_dir_all(&d).unwrap();
            let path = d.join("part.sc").to_string_lossy().to_string();
            let recovery = d.join("recovery");
            let boxed = json!({"length": 10, "width": 10, "height": 10});
            let mut s = Session::default();
            s.execute("solid.box", &boxed).unwrap();
            s.execute("file.save_as", &json!({"path": path})).unwrap();
            s.execute("parameters.add", &json!({"name": "unsaved", "expression": "1 mm"})).unwrap();
            let mut a = Autosaver::new(&recovery, Duration::ZERO).unwrap();
            assert!(a.save(&s).unwrap());
            let id = a.id.clone();
            drop(a);
            let write_newer = || {
                let mut other = Session::default();
                other.execute("doc.open", &json!({"path": path})).unwrap();
                other.execute("parameters.add", &json!({"name": "newer", "expression": "2 mm"})).unwrap();
                other.execute("file.save", &json!({})).unwrap();
                fs::read(&path).unwrap()
            };
            let mut newer = written_before_recovery.then(write_newer);
            let mut recovered = Session::default();
            recovered.execute("doc.recover", &json!({"dir": recovery.to_string_lossy(), "id": id})).unwrap();
            let newer = newer.take().unwrap_or_else(write_newer);

            let saved = recovered.execute("file.save", &json!({}));
            assert!(matches!(saved, Err(EngineError::FileChangedOnDisk(_))), "{written_before_recovery}: {saved:?}");
            assert_eq!(fs::read(&path).unwrap(), newer);
            fs::remove_dir_all(&d).unwrap();
        }
    }

    /// A recovered design goes by its file's name, as it did before the crash and as it does when
    /// the file is opened, whatever name the file holds. One renamed since it was saved, or never
    /// saved, goes by its own. It has unsaved changes either way, until it is saved.
    #[test]
    fn a_recovered_design_goes_by_its_files_name() {
        let recover = |recovery: &Path, s: &Session| {
            let mut a = Autosaver::new(recovery, Duration::ZERO).unwrap();
            assert!(a.save(s).unwrap());
            let id = a.id.clone();
            drop(a);
            let mut recovered = Session::default();
            recovered.execute("doc.recover", &json!({"dir": recovery.to_string_lossy(), "id": id})).unwrap();
            (recovered, id)
        };
        let d = dir("file-name");
        fs::create_dir_all(&d).unwrap();
        let recovery = d.join("recovery");
        let (plate, copy) = (d.join("Plate.sc"), d.join("Plate-b.sc"));
        let boxed = json!({"length": 10, "width": 10, "height": 10});
        let mut s = Session::default();
        s.execute("solid.box", &boxed).unwrap();
        s.execute("file.save_as", &json!({"path": plate})).unwrap();
        // Renamed outside the app: the file still holds the name `Plate`.
        fs::rename(&plate, &copy).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": copy})).unwrap();
        s.execute("parameters.add", &json!({"name": "unsaved", "expression": "1 mm"})).unwrap();
        assert_eq!((s.doc.name.as_str(), s.save_as_name().as_str()), ("Plate", "Plate-b"));

        let (mut recovered, id) = recover(&recovery, &s);
        assert_eq!((recovered.doc.name.as_str(), recovered.save_as_name().as_str()), ("Plate", "Plate-b"));
        assert!(recovered.is_dirty(), "recovered, not saved");
        // Recovered, and recovered again after another crash.
        let (again, _) = recover(&recovery, &recovered);
        assert_eq!(again.save_as_name(), "Plate-b");
        // A copy an earlier release wrote does not say whether the design was renamed.
        let sidecar = file(&recovery, &id, "json");
        let mut entry: serde_json::Value = serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
        assert_eq!(entry["saving"].as_object_mut().unwrap().remove("renamed"), Some(json!(false)));
        fs::write(&sidecar, serde_json::to_vec(&entry).unwrap()).unwrap();
        let mut old = Session::default();
        old.execute("doc.recover", &json!({"dir": recovery.to_string_lossy(), "id": id})).unwrap();
        assert_eq!(old.save_as_name(), "Plate-b");

        // Emptied, it still differs from its file.
        let mut emptied = recovered.scratch();
        emptied.doc = Arc::new(Document::new(&recovered.doc.name));
        assert!(emptied.is_dirty(), "a design left blank is still not what its file holds");
        // Renamed after the recovery, then before the crash.
        recovered.doc_mut().name = "Cover".into();
        assert_eq!(recovered.save_as_name(), "Cover");
        let (renamed, _) = recover(&recovery, &recovered);
        assert_eq!((renamed.save_as_name().as_str(), renamed.is_dirty()), ("Cover", true));
        // Saved, it is as any saved design: a name it had before is a new name now.
        recovered.execute("file.save", &json!({})).unwrap();
        assert_eq!((recovered.save_as_name().as_str(), recovered.is_dirty()), ("Plate-b", false));
        recovered.doc_mut().name = "Plate".into();
        assert_eq!((recovered.save_as_name().as_str(), recovered.is_dirty()), ("Plate", true));

        // Never saved to a file.
        let mut unsaved = Session::default();
        unsaved.execute("file.new", &json!({"name": "Sketchy"})).unwrap();
        unsaved.execute("solid.box", &boxed).unwrap();
        let (unsaved, _) = recover(&recovery, &unsaved);
        assert_eq!((unsaved.save_as_name().as_str(), unsaved.is_dirty()), ("Sketchy", true));
        fs::remove_dir_all(&d).unwrap();
    }

    /// With the file as the crashed app left it, a recovered design saves without a question.
    #[test]
    fn a_recovered_design_saves_over_its_unchanged_file() {
        let d = dir("unchanged-file");
        fs::create_dir_all(&d).unwrap();
        let path = d.join("part.sc").to_string_lossy().to_string();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("file.save_as", &json!({"path": path})).unwrap();
        s.execute("parameters.add", &json!({"name": "unsaved", "expression": "1 mm"})).unwrap();
        let mut a = Autosaver::new(&d.join("recovery"), Duration::ZERO).unwrap();
        assert!(a.save(&s).unwrap());
        let id = a.id.clone();
        drop(a);
        let mut recovered = Session::default();
        recovered.execute("doc.recover", &json!({"dir": d.join("recovery").to_string_lossy(), "id": id})).unwrap();
        recovered.execute("file.save", &json!({})).unwrap();
        assert!(!recovered.is_dirty());
        fs::remove_dir_all(&d).unwrap();
    }

    /// An autosave that failed on its worker, not collected yet when the design is saved or the
    /// app quits, does not stand in for the write due now.
    #[test]
    fn a_save_after_a_failed_background_write_still_brings_the_entry_up_to_date() {
        let failed_write = |a: &mut Autosaver, s: &Session| {
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(Err(EngineError::Other("autosave: the drive is full".into()))).unwrap();
            a.writing = Some(Writing { source: a.snapshot(s).source, done });
        };
        let d = dir("failed-write");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
        assert!(a.save(&s).unwrap());

        // Quitting: the design as it is now is written.
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        failed_write(&mut a, &s);
        assert!(a.save(&s).unwrap());
        assert_eq!(load(&d, &a.id).unwrap().0.features.len(), s.doc.features.len());

        // Saved to its file: no entry is left to offer at the next launch.
        s.execute("parameters.add", &json!({"name": "width", "expression": "1 mm"})).unwrap();
        failed_write(&mut a, &s);
        s.execute("file.save_as", &json!({"path": d.join("part.sc").to_string_lossy()})).unwrap();
        assert!(!a.save(&s).unwrap());
        assert!(!d.join(format!("{}.json", a.id)).exists(), "a saved design has no entry");
        a.discard();
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn recovery_dirs_are_named_per_platform() {
        assert_eq!(super::dir_under(Path::new("/data"), false), Path::new("/data/solidcraft/recovery"));
        assert_eq!(super::dir_under(Path::new("/data"), true), Path::new("/data/SolidCraft/recovery"));
    }

    use super::*;
    use serde_json::json;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("solidcraft-recovery-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    /// Ticks (bounded) until the autosave a tick started has been written and taken up, as the
    /// app's own frames would. A tick right after the one that started a write can find it still
    /// running under load and take nothing up, so a test that then changes the session (marking
    /// it saved) and checks the files would race the worker.
    fn tick_until_caught_up(a: &mut Autosaver, s: &Session) {
        let began = Instant::now();
        while !a.caught_up(s) {
            assert!(began.elapsed() < Duration::from_secs(30), "the autosave never caught up");
            std::thread::sleep(Duration::from_millis(1));
            a.tick(s, false).unwrap();
        }
    }

    #[test]
    fn a_closed_autosave_is_recoverable_while_a_copy_of_its_lock_is_open() {
        let d = dir("copied-lock");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        for close in [true, false] {
            let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
            assert!(a.save(&s).unwrap());
            let id = a.id.clone();
            let copy = a.lock.as_ref().unwrap().try_clone().unwrap();
            assert!(orphans(&d).is_empty(), "a live autosave stays hidden");
            if close {
                a.close(&s);
            } else {
                drop(a);
            }
            let probe = File::open(file(&d, &id, "lock")).unwrap();
            let probe_copy = probe.try_clone().unwrap();
            assert!(lock_is_available(probe), "the autosaver released its lock");
            let found = orphans(&d);
            assert_eq!(found.iter().map(|entry| &entry.id).collect::<Vec<_>>(), [&id]);
            drop(probe_copy);
            drop(copy);
            remove(&d, &id).unwrap();
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn caught_up_reuses_the_document_comparison_between_edits() {
        let d = dir("comparison");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::MAX).unwrap();
        s.execute("parameters.add", &json!({"name": "length", "expression": "10 mm"})).unwrap();
        assert!(a.save(&s).unwrap());
        let saved = s.doc.clone();
        s.execute("parameters.change", &json!({"name": "length", "expression": "20 mm"})).unwrap();

        DEEP_DOCUMENT_COMPARISONS.set(0);
        for _ in 0..10 {
            assert!(!a.caught_up(&s), "the edit still needs to be autosaved");
        }
        let comparisons = DEEP_DOCUMENT_COMPARISONS.get();

        // A replacement with the same content as the autosave must refresh the answer,
        // even with the same session revision and a different Arc from the saved snapshot.
        s.doc = Arc::new((*saved).clone());
        assert!(a.caught_up(&s), "the autosave already holds the replacement document");
        a.discard();
        fs::remove_dir_all(d).unwrap();
        assert!(comparisons <= 1, "10 checks of an unchanged edit compared the documents {comparisons} times");
    }

    #[test]
    fn plugin_data_autosave_recovers_edits_and_still_protects_the_original() {
        let d = dir("plugin-data");
        fs::create_dir_all(&d).unwrap();
        let source = d.join("original.json");
        let copy = d.join("copy.sc");
        let mut raw: serde_json::Value = serde_json::from_str(&Document::new("Partial").to_json()).unwrap();
        raw["plugin_data"] = json!({"tool/good.bin": "a2VwdA==", "tool/missing.bin": "!"});
        let original = raw.to_string().into_bytes();
        fs::write(&source, &original).unwrap();
        let mut s = Session::default();
        s.execute("doc.open", &json!({"path": source.to_string_lossy()})).unwrap();
        s.execute("parameters.add", &json!({"name":"width", "expression":"10 mm"})).unwrap();
        let recovery_dir = d.join("recovery");
        let mut autosave = Autosaver::new(&recovery_dir, Duration::ZERO).unwrap();
        assert!(autosave.save(&s).unwrap(), "missing plugin data must never disable autosave");
        let id = autosave.id.clone();
        drop(autosave);
        let (bytes, entry) = load_package(&recovery_dir, &id).unwrap();
        let mut recovered = restore_bytes(&bytes, entry.path.as_deref()).unwrap();
        assert_eq!(recovered.doc.params.len(), 1);
        assert_eq!(recovered.doc.plugin_data["tool/good.bin"].as_bytes(), b"kept");
        assert_eq!(recovered.doc.plugin_data.warnings(), s.doc.plugin_data.warnings());
        assert!(recovered.execute("file.save_as", &json!({"path": source.to_string_lossy(), "overwrite": true})).is_err());
        recovered.execute("file.save_as", &json!({"path": copy.to_string_lossy()})).unwrap();
        recovered.execute("parameters.add", &json!({"name":"height", "expression":"20 mm"})).unwrap();
        assert!(capture_bytes(&recovered).is_ok(), "autosave remains available after Save As");
        let mut second = restore_bytes(&capture_bytes(&recovered).unwrap(), Some(&copy.to_string_lossy())).unwrap();
        assert_eq!(second.doc.params.len(), 2);
        second.execute("file.save", &json!({})).unwrap();
        assert!(second.execute("file.save_as", &json!({"path": source.to_string_lossy(), "overwrite": true})).is_err());
        assert_eq!(fs::read(&source).unwrap(), original);
        remove(&recovery_dir, &id).unwrap();
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn autosave_only_unsaved_changes_and_recover_after_a_crash() {
        let d = dir("crash");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        assert!(!a.save(&s).unwrap(), "nothing unsaved");
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(!a.tick(&s, false).unwrap(), "not due yet");
        assert!(a.tick(&s, true).unwrap(), "after a big operation");
        assert!(!a.save(&s).unwrap(), "unchanged since the last autosave");
        // Our own entry is locked: not offered.
        assert!(orphans(&d).is_empty());
        // The app dies without closing (the lock goes with the process).
        drop(a);
        let found = orphans(&d);
        assert_eq!(found.len(), 1);
        let (doc, entry) = load(&d, &found[0].id).unwrap();
        assert_eq!(doc, *s.doc);
        assert_eq!(entry.features, 1);
        remove(&d, &entry.id).unwrap();
        assert!(orphans(&d).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn form_draft_edits_are_autosaved_even_when_the_document_revision_stays_the_same() {
        let d = dir("form-draft");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
        let id = a.id.clone();
        let initial = s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        assert!(a.save(&s).unwrap());
        let revision = s.revision;
        let moved = s.execute("form.prototype.set_vertices", &json!({"vertices":[0],"positions":[[-5,-5,-6]]})).unwrap();
        assert_eq!(s.revision, revision, "editing Form points leaves the document revision alone");
        assert!(a.save(&s).unwrap(), "the new cage must be written");
        assert!(!a.save(&s).unwrap());
        s.linked_bodies = false;
        assert!(a.save(&s).unwrap(), "the recovered design must remember how it saves linked bodies");

        s.execute("form.prototype.tool.begin", &json!({})).unwrap();
        let preview = s.execute("form.prototype.tool.preview", &json!({"topology":{"tool":"delete_faces","faces":[0]}})).unwrap();
        assert_ne!(preview["faces"], moved["faces"]);
        assert!(!a.save(&s).unwrap(), "an unaccepted tool does not replace the autosaved source");
        drop(a);

        let mut recovered = Session::default();
        recovered.execute("doc.recover", &json!({"dir":d,"id":id})).unwrap();
        let draft = recovered.execute("form.prototype.inspect", &json!({})).unwrap();
        assert!(!recovered.linked_bodies);
        assert!(recovered.is_dirty());
        assert_eq!(recovered.doc.features.len(), 0);
        assert_eq!(draft["points"], moved["points"]);
        assert_eq!(draft["faces"], moved["faces"]);
        assert_eq!(draft["tool_preview"], false);
        assert_eq!(recovered.execute("form.prototype.undo", &json!({})).unwrap()["points"], initial["points"]);
        assert_eq!(recovered.execute("form.prototype.redo", &json!({})).unwrap()["points"], moved["points"]);
        recovered.execute("form.prototype.close", &json!({})).unwrap();
        assert!(!recovered.is_dirty(), "cancelling a new draft restores its clean base");
        remove(&d, &id).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn staged_form_recovery_attaches_atomically_without_replacing_the_evaluated_model() {
        let mut source = Session::default();
        source.execute("solid.box", &json!({"length":4,"width":5,"height":6})).unwrap();
        source.mark_saved();
        source.execute("form.prototype.create", &json!({"size":8,"levels":0})).unwrap();
        let source_inspect = source.execute("form.prototype.inspect", &json!({})).unwrap();
        let (document, draft) = solidcraft_io::read_recovery_container(&capture_bytes(&source).unwrap()).unwrap();
        let draft = draft.unwrap();
        let mut staged = Session::opened(document.clone(), None);
        let state = staged.model.state();
        let document_id = staged.document_id.clone();
        let mut wrong = document.clone();
        wrong.name = "Different base".into();
        assert!(attach_draft(&mut staged, &wrong, &draft).is_err());
        assert!(attach_draft(&mut staged, &document, b"invalid draft").is_err());
        // Opened on a kernel of its own, it is the same design still.
        staged.opened_on(solidcraft_doc::kernel_stamp::RunsOn::only(solidcraft_kernel::held_kernel::WorkKernel::solidcore()));
        assert!(staged.forms_prototype.is_none());
        assert!(Arc::ptr_eq(&state, &staged.model.state()));
        assert!(!staged.is_dirty());
        attach_draft(&mut staged, &document, &draft).unwrap();
        assert!(Arc::ptr_eq(&state, &staged.model.state()), "draft attachment must not re-evaluate the base timeline");
        assert_eq!(staged.document_id, document_id);
        assert_eq!(staged.execute("form.prototype.inspect", &json!({})).unwrap()["points"], source_inspect["points"]);
        assert!(attach_draft(&mut staged, &document, &draft).is_err(), "an active editor cannot be replaced by a late attachment");
        staged.execute("form.prototype.close", &json!({})).unwrap();
        assert!(!staged.is_dirty(), "Cancel preserves the saved base state");
    }

    #[test]
    fn recovered_form_keeps_dirty_baseline_when_a_placement_was_uncaptured() {
        let mut session = Session::default();
        let component = session.execute("component.create", &json!({"name":"Move this component","grounded":false})).unwrap();
        session.mark_saved();
        let occurrence = component["occurrence"].as_u64().unwrap();
        session.execute("occurrence.move", &json!({"occurrence":occurrence,"translate":[4,0,0],"capture":false})).unwrap();
        assert!(session.moved_uncaptured() && !session.document_differs());
        session.execute("form.prototype.create", &json!({})).unwrap();
        assert!(form_revision(&session).unwrap().1);
        let mut recovered = restore_bytes(&capture_bytes(&session).unwrap(), None).unwrap();
        recovered.execute("form.prototype.close", &json!({})).unwrap();
        assert!(recovered.is_dirty());
    }

    #[test]
    fn recovery_package_restores_an_edited_form_without_replacing_its_saved_feature() {
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":10,"segments":[1,1,1],"levels":1})).unwrap();
        let id = s.execute("form.prototype.commit", &json!({"tolerance":0.05})).unwrap()["feature"].as_u64().unwrap();
        s.mark_saved();
        let original = s.doc.clone();
        s.execute("form.edit", &json!({"feature":id})).unwrap();
        let refined = s.execute("form.prototype.refine", &json!({"faces":[0],"counts":[2,2]})).unwrap();
        let prepared = s.scratch().compute_commands(&[("form.prototype.commit".into(), json!({"tolerance":0.05}))], None).unwrap();
        let before_options = form_revision(&s);
        let options = s.execute("form.prototype.finish_options", &json!({"tolerance":"0.04 mm","operation":"subtract"})).unwrap();
        assert_ne!(form_revision(&s), before_options, "changing only Finish options updates autosave");
        assert_eq!(options, json!({"tolerance":"0.04 mm","operation":"cut"}));
        assert!(s.accept_commands(prepared).is_err(), "a prepared Finish cannot override newer output choices");
        assert!(s.execute("form.prototype.finish_options", &json!({"tolerance":"2 mm","operation":"new"})).is_err());
        assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap()["finish_options"], options);
        let bytes = capture_bytes(&s).unwrap();
        assert_eq!(solidcraft_io::read_design(&bytes).unwrap(), *original, "normal Open sees the base document");
        let mut recovered = restore_bytes(&bytes, Some("Example.sc")).unwrap();
        assert_eq!(recovered.path.as_deref(), Some("Example.sc"));
        assert_eq!(*recovered.doc, *original);
        let draft = recovered.execute("form.prototype.inspect", &json!({})).unwrap();
        assert_eq!(draft["editing_feature"], id);
        assert_eq!(draft["hierarchy"], refined["hierarchy"]);
        assert_eq!(draft["points"], refined["points"]);
        assert_eq!(draft["finish_options"], options);
        assert_eq!(recovered.execute("form.prototype.undo", &json!({})).unwrap()["finish_options"], options);
        recovered.execute("form.prototype.redo", &json!({})).unwrap();

        let mut cancel = restore_bytes(&bytes, Some("Example.sc")).unwrap();
        cancel.execute("form.prototype.close", &json!({})).unwrap();
        assert_eq!(*cancel.doc, *original);
        assert!(!cancel.is_dirty());
        let reply = recovered.execute("form.prototype.commit", &json!({"operation":"new"})).unwrap();
        assert_eq!(reply["feature"], id, "finishing edits the same feature");
        assert_eq!(recovered.doc.features.len(), 1);
        assert_ne!(*recovered.doc, *original);
        let feature = recovered.doc.feature(id).unwrap();
        let crate::doc::FeatureKind::Form { tolerance, operation, .. } = &feature.kind else { panic!("not a Form") };
        assert_eq!(*operation, crate::doc::Operation::NewBody);
        assert_eq!(recovered.doc.eval(tolerance.as_str(), crate::doc::expr::Kind::Length).unwrap(), 0.04);
    }

    #[test]
    fn corrupt_form_recovery_keeps_both_the_open_design_and_the_entry() {
        let d = dir("bad-form-draft");
        let mut s = Session::default();
        s.execute("form.prototype.create", &json!({"size":8})).unwrap();
        let expected = s.execute("form.prototype.inspect", &json!({})).unwrap();
        let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
        assert!(a.save(&s).unwrap());
        let id = a.id.clone();
        drop(a);
        let bad = solidcraft_io::write_recovery_container(&s.doc, Some(br#"{"version":999}"#)).unwrap();
        fs::write(design_file(&d, &id), bad).unwrap();
        assert!(s.execute("doc.recover", &json!({"dir":d,"id":id,"discard":true})).is_err());
        assert_eq!(s.execute("form.prototype.inspect", &json!({})).unwrap(), expected);
        assert_eq!(orphans(&d).len(), 1);
        remove(&d, &id).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// A design's drawings are part of it (#3890), so a change to a drawing alone is unsaved
    /// work: it is autosaved, and after a crash it comes back with the design.
    #[test]
    fn a_drawing_change_alone_is_autosaved_and_recovered() {
        let d = dir("drawing");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("drawing.create", &json!({"name": "Box drawing"})).unwrap();
        s.mark_saved();
        assert!(!a.save(&s).unwrap(), "nothing unsaved");
        s.execute("drawing.properties.set", &json!({"values": {"author": "Jane Doe"}})).unwrap();
        assert!(a.save(&s).unwrap(), "the drawing's change is unsaved");
        drop(a);
        let found = orphans(&d);
        assert_eq!(found.len(), 1);
        let (doc, entry) = load(&d, &found[0].id).unwrap();
        assert_eq!(doc.drawings, s.doc.drawings);
        assert_eq!(doc, *s.doc);
        remove(&d, &entry.id).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// A drawing that breaks a rule of the record would keep the whole autosave from opening:
    /// the autosave keeps the rest of the design, and its error names the drawing and the rule.
    #[test]
    fn an_autosave_leaves_out_a_drawing_that_breaks_a_rule() {
        let d = dir("broken-drawing");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("drawing.create", &json!({"name": "Kept"})).unwrap();
        s.execute("drawing.create", &json!({"name": "Broken"})).unwrap();
        let mut doc = (*s.doc).clone();
        let broken = doc.drawings.iter_mut().find(|d| d.name == "Broken").unwrap();
        Arc::make_mut(broken).language = "?".into();
        s.doc = Arc::new(doc);
        let error = a.save(&s).unwrap_err().to_string();
        assert!(error.starts_with(r#"drawing "Broken" ("#) && error.contains(") left out: the language is not"), "{error}");
        assert!(!a.save(&s).unwrap(), "written: not again until the design changes");
        drop(a);
        let found = orphans(&d);
        assert_eq!(found.len(), 1);
        let (doc, entry) = load(&d, &found[0].id).unwrap();
        assert_eq!(doc.features, s.doc.features);
        assert_eq!(doc.drawings.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Kept"]);
        remove(&d, &entry.id).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// What is shown and hidden is not part of the design's undo history but is restored with it:
    /// the autosave keeps a hidden body hidden (K9' check, gap G3).
    #[test]
    fn an_autosave_keeps_what_is_hidden() {
        let d = dir("hidden");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"})).unwrap();
        s.execute("browser.visibility", &json!({"items": ["Box"], "visible": false})).unwrap();
        assert!(!s.visibility.is_empty());
        assert!(a.save(&s).unwrap());
        drop(a);
        let found = orphans(&d);
        let (doc, entry) = load(&d, &found[0].id).unwrap();
        assert_eq!(doc.visibility, s.visibility);
        remove(&d, &entry.id).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// A drawing too large to save would fail the whole autosave: it is left out like one that
    /// breaks a rule, the rest is written, and the error names it (K9' check, gap G2).
    #[test]
    fn an_autosave_leaves_out_a_drawing_too_large_to_save() {
        let d = dir("huge-drawing");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.execute("drawing.create", &json!({"name": "Kept"})).unwrap();
        let items = vec!["0"; 2_000_000].join(",");
        let format = solidcraft_doc::format::DRAWING.format_string(1);
        let huge = solidcraft_doc::drawing::Drawing::from_json(&format!(
            r#"{{"format":"{format}","id":"0000000000002","name":"Huge","sources":[],"language":"en","sheets":[{{"id":"0000000000003","name":"S","sheet":{{"size":{{"standard":"a4"}}}}}}],"properties":{{"com.example":{{"items":[{items}]}}}}}}"#
        ))
        .unwrap();
        let mut doc = (*s.doc).clone();
        doc.drawings.push(Arc::new(huge));
        s.doc = Arc::new(doc);
        let error = a.save(&s).unwrap_err().to_string();
        assert!(error.starts_with(r#"drawing "Huge" ("#) && error.contains("left out: drawing too large to save"), "{error}");
        drop(a);
        let found = orphans(&d);
        assert_eq!(found.len(), 1);
        let (doc, entry) = load(&d, &found[0].id).unwrap();
        assert_eq!(doc.drawings.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Kept"]);
        remove(&d, &entry.id).unwrap();
        let _ = fs::remove_dir_all(&d);
    }

    /// A tick doesn't wait for the autosave (#3044): it starts the write on a worker and
    /// returns; the outcome is taken up by a later tick, and nothing new starts meanwhile. The
    /// entry is the design as it was when the write started, even when it changed since.
    #[test]
    fn autosave_writes_on_a_worker_and_a_later_tick_takes_it_up() {
        let d = dir("worker");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let written = s.doc.clone();
        assert!(a.tick(&s, false).unwrap(), "a write started");
        assert!(a.writing.is_some(), "and runs on its own thread");
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "center": [20, 0, 2.5], "operation": "new"})).unwrap();
        // Ticks while it runs start nothing; the one that finds it ended takes it up and,
        // the design having changed since, starts the next write.
        let began = Instant::now();
        while !a.tick(&s, false).unwrap() {
            assert!(a.writing.is_some(), "nothing new starts while the write runs");
            assert!(began.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(a.has_entry);
        assert!(a.last.as_ref().is_some_and(|source| Arc::ptr_eq(&source.doc, &written)), "the first write was the design as it started");
        assert!(a.writing.as_ref().is_some_and(|w| Arc::ptr_eq(&w.source.doc, &s.doc)), "the next one writes the changed design");
        drop(a);
        let found = orphans(&d);
        assert_eq!(found.len(), 1);
        assert_eq!(load(&d, &found[0].id).unwrap().0, *s.doc, "dropping the autosaver lets its write end");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_due_autosave_waiting_behind_a_write_remains_due() {
        let d = dir("queued-worker");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::MAX).unwrap();
        s.execute("parameters.add", &json!({"name": "length", "expression": "10 mm"})).unwrap();

        // Hold the first write's completion until the next requested autosave has seen
        // the worker busy, regardless of how quickly the host can write a file.
        let first = a.begin(&s).unwrap();
        let (complete, done) = std::sync::mpsc::channel();
        a.writing = Some(Writing { source: first.source.clone(), done });
        s.execute("parameters.change", &json!({"name": "length", "expression": "20 mm"})).unwrap();
        assert!(!a.tick(&s, true).unwrap(), "the first autosave is still writing");
        complete.send(first.write()).unwrap();

        assert!(a.tick(&s, false).unwrap(), "the pending autosave starts as soon as the first write finishes");
        let id = a.id.clone();
        drop(a);
        assert_eq!(load(&d, &id).unwrap().0, *s.doc);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn an_app_restarted_in_the_same_second_still_offers_the_crashed_ones_work() {
        let d = dir("restart");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(a.save(&s).unwrap());
        drop(a);
        let b = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        let found = orphans(&d);
        assert_eq!(found.len(), 1, "the crashed app's entry is offered");
        assert_ne!(found[0].id, b.id);
        let _ = fs::remove_dir_all(&d);
    }

    /// `doc.recovery_discard` deletes recovery entries only (#205): a folder and id that merely
    /// name someone's design, or a `<id>.json` describing another entry, delete nothing.
    #[test]
    fn discarding_refuses_what_is_not_a_recovery_entry() {
        let d = dir("discard");
        fs::create_dir_all(&d).unwrap();
        let part = d.join("part.solidcraft");
        fs::write(&part, solidcraft_io::write_design(&Document::default()).unwrap()).unwrap();
        let mut s = Session::default();
        let discard = |s: &mut Session, id: &str| s.execute("doc.recovery_discard", &json!({"dir": d.to_string_lossy(), "id": id}));
        let e = discard(&mut s, "part").unwrap_err();
        assert!(e.to_string().contains("no recovered design `part`"), "{e}");
        let other = Entry { id: "other".into(), path: None, name: "x".into(), saved_at: 1, features: 0 };
        fs::write(d.join("part.json"), serde_json::to_vec(&other).unwrap()).unwrap();
        assert!(discard(&mut s, "part").is_err());
        assert!(discard(&mut s, "../part").is_err());
        assert!(part.exists() && d.join("part.json").exists(), "nothing deleted");
        // A real entry still goes.
        let mine = Entry { id: "part".into(), ..other };
        fs::write(d.join("part.json"), serde_json::to_vec(&mine).unwrap()).unwrap();
        assert_eq!(discard(&mut s, "part").unwrap()["discarded"], json!(["part"]));
        assert!(!part.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// `doc.recover {discard: true}` opens a real entry and then deletes it; given a folder and
    /// id that only name someone's design, it deletes nothing (#205 review).
    #[test]
    fn recover_with_discard_deletes_only_the_entry_it_opened() {
        let d = dir("recover-discard");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(a.save(&s).unwrap());
        let id = a.id.clone();
        let mut t = Session::default();
        // The app that writes it still runs: its copy stays, and the reply says so.
        let r = t.execute("doc.recover", &json!({"dir": d.to_string_lossy(), "id": id, "discard": true})).unwrap();
        assert!(r["features"] == 1 && r["warnings"][0].as_str().is_some_and(|w| w.contains(IN_USE)), "{r}");
        assert!(load(&d, &id).is_ok());
        drop(a);
        // A checkpoint can still take the design out again: the copy stays, and is there after it did.
        let checkpoint = t.checkpoint();
        let r = t.execute("doc.recover", &json!({"dir": d.to_string_lossy(), "id": id, "discard": true})).unwrap();
        assert!(r["features"] == 1 && r["warnings"][0].as_str().is_some_and(|w| w.contains(CHECKPOINT_OPEN)), "{r}");
        t.restore_checkpoint(checkpoint).unwrap();
        assert!(load(&d, &id).is_ok() && orphans(&d).iter().any(|e| e.id == id));
        let r = t.execute("doc.recover", &json!({"dir": d.to_string_lossy(), "id": id, "discard": true})).unwrap();
        assert_eq!((&r["features"], &r["document_id"]), (&json!(1), &json!(t.document_id)), "{r}");
        assert!(r.get("warnings").is_none(), "{r}");
        assert!(orphans(&d).is_empty() && !file(&d, &id, "json").exists() && !file(&d, &id, solidcraft_io::DESIGN_EXT).exists());
        let part = d.join("part.solidcraft");
        fs::write(&part, solidcraft_io::write_design(&Document::default()).unwrap()).unwrap();
        assert!(t.execute("doc.recover", &json!({"dir": d.to_string_lossy(), "id": "part", "discard": true})).is_err());
        assert!(part.exists());
        let _ = fs::remove_dir_all(&d);
    }

    /// A recovery folder with `count` copies: the first of a design with one box, the next with two.
    fn copies(tag: &str, count: usize) -> (PathBuf, Vec<String>) {
        let d = dir(tag);
        let mut ids = Vec::new();
        for n in 1..=count {
            let mut s = Session::default();
            for _ in 0..n {
                s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "operation": "new"})).unwrap();
            }
            let mut a = Autosaver::new(&d, Duration::from_secs(3600)).unwrap();
            assert!(a.save(&s).unwrap());
            ids.push(a.id.clone());
        }
        (d, ids)
    }

    fn left(d: &Path) -> Vec<String> {
        let mut ids: Vec<String> = orphans(d).into_iter().map(|e| e.id).collect();
        ids.sort();
        ids
    }

    fn sorted(ids: &[String]) -> Vec<String> {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    }

    fn hold(s: &mut Session) -> serde_json::Value {
        s.execute("edit.checkpoint", &json!({"internal": true, "held": true})).unwrap()["checkpoint"].clone()
    }

    fn forget(s: &mut Session, id: &serde_json::Value) -> serde_json::Value {
        s.execute("edit.restore_checkpoint", &json!({"checkpoint": id, "forget": true})).unwrap()
    }

    fn go_back(s: &mut Session, id: &serde_json::Value) {
        s.execute("edit.restore_checkpoint", &json!({"checkpoint": id})).unwrap();
    }

    fn recover_discarding(s: &mut Session, d: &Path, id: &str) {
        s.execute("doc.recover", &json!({"dir": d, "id": id, "discard": true})).unwrap();
    }

    /// #43621: in batches inside each other the copy goes with the outermost one that stands, and stays
    /// when that goes back, however the inner one ended.
    #[test]
    fn a_discarded_copy_goes_only_when_the_outermost_batch_stands() {
        for (inner_stands, outer_stands) in [(true, true), (true, false), (false, true), (false, false)] {
            // A checkpoint a step took itself, which outlives the batch, changes nothing.
            for own in [false, true] {
                let (d, ids) = copies("nested", 1);
                let mut s = Session::default();
                let outer = hold(&mut s);
                let inner = hold(&mut s);
                if own {
                    s.checkpoint();
                }
                recover_discarding(&mut s, &d, &ids[0]);
                assert_eq!(left(&d), ids, "while they run");
                if inner_stands {
                    forget(&mut s, &inner);
                } else {
                    go_back(&mut s, &inner);
                }
                assert_eq!(left(&d), ids, "the outer one still runs");
                if outer_stands {
                    let reply = forget(&mut s, &outer);
                    assert!(reply.get("recovery_kept").is_none(), "{reply}");
                } else {
                    go_back(&mut s, &outer);
                }
                let gone = inner_stands && outer_stands;
                assert_eq!((left(&d).is_empty(), s.doc.features.len()), (gone, usize::from(gone)), "{inner_stands} {outer_stands} {own}");
                let _ = fs::remove_dir_all(&d);
            }
        }
    }

    /// #43621: two copies recovered in one batch are both deleted or both kept; going back to a
    /// checkpoint between them keeps the second only.
    #[test]
    fn two_copies_discarded_in_one_batch_go_or_stay_together() {
        for how in ["stands", "goes back", "goes back between"] {
            let (d, ids) = copies("two", 2);
            let mut s = Session::default();
            let held = hold(&mut s);
            recover_discarding(&mut s, &d, &ids[0]);
            let between = json!(s.checkpoint());
            recover_discarding(&mut s, &d, &ids[1]);
            assert_eq!(left(&d), sorted(&ids), "{how}");
            match how {
                "stands" => {
                    forget(&mut s, &held);
                    assert!(left(&d).is_empty());
                }
                "goes back" => {
                    go_back(&mut s, &held);
                    assert_eq!(left(&d), sorted(&ids));
                }
                _ => {
                    go_back(&mut s, &between);
                    forget(&mut s, &held);
                    assert_eq!((left(&d), s.doc.features.len()), (vec![ids[1].clone()], 1));
                }
            }
            let _ = fs::remove_dir_all(&d);
        }
    }

    /// #43621: work written to the same copy while the batch runs is not what was recovered: it stays,
    /// and the reply says so with its path.
    #[test]
    fn a_copy_written_again_during_the_batch_stays() {
        let (d, ids) = copies("rewritten", 1);
        let mut s = Session::default();
        let held = hold(&mut s);
        recover_discarding(&mut s, &d, &ids[0]);
        let mut newer = Session::default();
        for _ in 0..3 {
            newer.execute("solid.box", &json!({"length": 20, "width": 10, "height": 10, "operation": "new"})).unwrap();
        }
        let path = design_file(&d, &ids[0]);
        fs::write(&path, solidcraft_io::write_design(&newer.doc).unwrap()).unwrap();
        let kept = forget(&mut s, &held)["recovery_kept"].to_string();
        assert!(kept.contains("written again") && kept.contains(&ids[0]), "{kept}");
        assert_eq!(load(&d, &ids[0]).unwrap().0.features.len(), 3);
        let _ = fs::remove_dir_all(&d);
    }

    /// #43621: a copy that cannot be deleted when the batch stands is named with its path.
    #[cfg(unix)]
    #[test]
    fn a_copy_that_cannot_be_deleted_is_named() {
        use std::os::unix::fs::PermissionsExt;
        let (d, ids) = copies("locked", 1);
        let mut s = Session::default();
        let held = hold(&mut s);
        recover_discarding(&mut s, &d, &ids[0]);
        fs::set_permissions(&d, fs::Permissions::from_mode(0o555)).unwrap();
        // (An administrator may delete there all the same.)
        let refused = fs::write(d.join("probe"), "x").is_err();
        let reply = forget(&mut s, &held);
        fs::set_permissions(&d, fs::Permissions::from_mode(0o755)).unwrap();
        let kept = reply["recovery_kept"].to_string();
        assert_eq!(refused, kept.contains("could not be deleted") && kept.contains(&ids[0]), "{reply}");
        assert_eq!(left(&d).len(), usize::from(refused));
        let _ = fs::remove_dir_all(&d);
    }

    /// #43621: going back over an unsaved design brings its own work back, still unsaved, and keeps the copy.
    #[test]
    fn going_back_over_an_unsaved_design_keeps_its_work_and_the_copy() {
        let (d, ids) = copies("unsaved", 1);
        let mut s = Session::default();
        for _ in 0..2 {
            s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
        }
        let before = (s.document_id.clone(), s.doc.features.len());
        let held = hold(&mut s);
        recover_discarding(&mut s, &d, &ids[0]);
        assert_ne!(s.document_id, before.0);
        go_back(&mut s, &held);
        assert_eq!((s.document_id.clone(), s.doc.features.len()), before);
        assert!(s.is_dirty());
        assert_eq!(left(&d), ids);
        let _ = fs::remove_dir_all(&d);
    }

    /// #43621: an app that ends while the batch runs offers the copy again at its next start.
    #[test]
    fn an_app_that_ends_during_the_batch_leaves_the_copy() {
        let (d, ids) = copies("ended", 1);
        let mut s = Session::default();
        hold(&mut s);
        recover_discarding(&mut s, &d, &ids[0]);
        drop(s);
        assert_eq!(left(&d), ids);
        let _ = fs::remove_dir_all(&d);
    }

    /// #43621: `doc.recovery_discard` in a batch waits for it too, and its reply does not call the
    /// copies deleted; on its own it deletes at once.
    #[test]
    fn recovery_discard_in_a_batch_waits_until_it_stands() {
        for all in [false, true] {
            for stands in [false, true] {
                let (d, ids) = copies("discard-batch", 1);
                let mut s = Session::default();
                let held = hold(&mut s);
                let params = if all { json!({"dir": d, "all": true}) } else { json!({"dir": d, "id": ids[0]}) };
                let reply = s.execute("doc.recovery_discard", &params).unwrap();
                assert_eq!((&reply["discarded"], &reply["after_batch"]), (&json!([]), &json!(ids)), "{reply}");
                assert_eq!(left(&d), ids);
                if stands {
                    forget(&mut s, &held);
                } else {
                    go_back(&mut s, &held);
                }
                assert_eq!(left(&d).is_empty(), stands, "all {all}");
                if !stands {
                    let reply = s.execute("doc.recovery_discard", &params).unwrap();
                    assert_eq!(reply["discarded"], json!(ids), "{reply}");
                    assert!(reply.get("after_batch").is_none() && left(&d).is_empty(), "{reply}");
                }
                let _ = fs::remove_dir_all(&d);
            }
        }
    }

    /// #43621: a client that may only read the recovery folder lists and opens copies there but deletes
    /// none, and is refused before anything is opened. One that may write there discards as before.
    #[test]
    fn discarding_a_copy_needs_a_folder_that_may_be_written() {
        use solidcraft_io::vfs::{PathScope, scoped};
        let (d, ids) = copies("write-scope", 1);
        let writable = PathScope::new([d.clone()]);
        let read_only = writable.clone().with_read_only([d.clone()]);
        let recover = json!({"dir": d, "id": ids[0]});
        let mut recover_discard = recover.clone();
        recover_discard["discard"] = json!(true);
        let calls =
            [("doc.recovery_discard", recover.clone()), ("doc.recovery_discard", json!({"dir": d, "all": true})), ("doc.recover", recover_discard)];
        let mut s = Session::default();
        let before = s.document_id.clone();
        for (command, params) in &calls {
            let refused = scoped(Some(read_only.clone()), || s.execute(command, params));
            assert!(refused.is_err(), "{command} {params}");
            assert_eq!((&s.document_id, s.doc.features.len()), (&before, 0), "{command}: nothing opened");
            assert_eq!(left(&d), ids, "{command} {params}");
        }
        let listed = scoped(Some(read_only.clone()), || s.execute("doc.recovery_list", &json!({"dir": d}))).unwrap();
        assert!(listed.to_string().contains(&ids[0]), "{listed}");
        scoped(Some(read_only), || s.execute("doc.recover", &recover)).unwrap();
        assert_eq!((s.doc.features.len(), left(&d)), (1, ids));
        let _ = fs::remove_dir_all(&d);
        for (command, _) in &calls {
            let (d, ids) = copies("write-scope-allowed", 1);
            let params = if *command == "doc.recover" { json!({"dir": d, "id": ids[0], "discard": true}) } else { json!({"dir": d, "id": ids[0]}) };
            scoped(Some(PathScope::new([d.clone()])), || Session::default().execute(command, &params)).unwrap();
            assert!(left(&d).is_empty(), "{command}");
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn saving_drops_the_entry_and_a_clean_close_leaves_nothing() {
        let d = dir("clean");
        let mut s = Session::default();
        let mut a = Autosaver::new(&d, Duration::ZERO).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        assert!(a.tick(&s, false).unwrap());
        tick_until_caught_up(&mut a, &s);
        s.mark_saved();
        a.tick(&s, false).unwrap();
        assert!(!file(&d, &a.id, solidcraft_io::DESIGN_EXT).exists());
        a.close(&s);
        assert_eq!(fs::read_dir(&d).unwrap().count(), 0);
        // Closing with unsaved changes keeps them for the next launch.
        let b = Autosaver::new(&d, Duration::ZERO).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        b.close(&s);
        assert_eq!(orphans(&d).len(), 1);
        assert!(load(&d, "../etc").is_err());
        let _ = fs::remove_dir_all(&d);
    }

    /// A corrupted or hostile recovery entry must not consume unbounded memory at startup.
    /// A metadata file exactly at the limit is still accepted.
    #[test]
    fn oversized_recovery_metadata_does_not_hide_valid_entries() {
        let d = dir("bounded-metadata");
        fs::create_dir_all(&d).unwrap();
        let good = Entry { id: "good".into(), path: None, name: "good".into(), saved_at: 1, features: 0 };
        let mut boundary = Entry { id: "boundary".into(), path: None, name: String::new(), saved_at: 2, features: 0 };
        let base_len = serde_json::to_vec(&boundary).unwrap().len();
        boundary.name = "x".repeat((1 << 20) - base_len);
        let oversized = Entry { id: "oversized".into(), name: "x".repeat(1 << 20), ..good.clone() };
        for entry in [&good, &boundary, &oversized] {
            fs::write(file(&d, &entry.id, solidcraft_io::DESIGN_EXT), solidcraft_io::write_design(&Document::default()).unwrap()).unwrap();
            fs::write(file(&d, &entry.id, "json"), serde_json::to_vec(entry).unwrap()).unwrap();
        }
        assert_eq!(fs::metadata(file(&d, "boundary", "json")).unwrap().len(), 1 << 20);
        assert!(fs::metadata(file(&d, "oversized", "json")).unwrap().len() > 1 << 20);
        let mut ids: Vec<String> = orphans(&d).into_iter().map(|e| e.id).collect();
        ids.sort();
        assert_eq!(ids, ["boundary", "good"]);
        assert_eq!(load(&d, "good").unwrap().1, good);
        assert_eq!(load(&d, "boundary").unwrap().1, boundary);
        assert!(load(&d, "oversized").is_err());
        assert!(remove(&d, "oversized").is_err());
        assert!(file(&d, "oversized", "json").exists(), "invalid metadata must not delete a design");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A mismatched metadata ID must not redirect the recovered design's save path.
    #[test]
    fn recovery_metadata_id_must_match_its_filename() {
        let d = dir("metadata-id");
        fs::create_dir_all(&d).unwrap();
        let wrong = Entry { id: "other".into(), path: Some("/unrelated-design.solidcraft".into()), name: "wrong".into(), saved_at: 1, features: 0 };
        fs::write(file(&d, "actual", "json"), serde_json::to_vec(&wrong).unwrap()).unwrap();
        for id in ["actual", "other"] {
            fs::write(file(&d, id, solidcraft_io::DESIGN_EXT), solidcraft_io::write_design(&Document::default()).unwrap()).unwrap();
        }
        assert!(orphans(&d).is_empty(), "metadata under another ID must not be offered");
        assert!(load(&d, "actual").is_err(), "a mismatched path must not become the next save target");
        assert!(remove(&d, "actual").is_err());
        assert!(file(&d, "actual", solidcraft_io::DESIGN_EXT).exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// A device posing as a JSON file must not block the startup recovery scan.
    #[cfg(target_os = "linux")]
    #[test]
    fn recovery_scan_skips_non_regular_metadata_files() {
        use std::os::unix::fs::symlink;

        let d = dir("device-metadata");
        fs::create_dir_all(&d).unwrap();
        symlink("/dev/zero", file(&d, "device", "json")).unwrap();
        assert!(orphans(&d).is_empty());
        assert!(load(&d, "device").is_err());
        assert!(remove(&d, "device").is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    /// #5064: a design that kills the app while it is being reopened must not be blindly
    /// reopened every launch. The marker survives the death, the next launch sees what the
    /// last one died on, and a healthy session clears it by itself.
    #[test]
    fn reopen_guard_survives_a_session_that_died_mid_reopen() {
        let d = dir("reopen-guard");
        assert!(stuck_reopen(&d).is_empty(), "no marker: nothing is stuck");
        begin_reopen(&d, &[]);
        assert!(!d.join(REOPEN_MARKER).exists(), "nothing to reopen writes no marker");

        let paths = vec!["/d/one.solidcraft".to_string(), "/d/two.solidcraft".to_string()];
        begin_reopen(&d, &paths);
        assert_eq!(stuck_reopen(&d), paths);
        // The first design opens; the session dies on the second.
        reopen_finished(&d, "/d/one.solidcraft");
        assert_eq!(stuck_reopen(&d), vec!["/d/two.solidcraft".to_string()]);
        // The skip clears the marker so the launch after it reopens normally.
        clear_reopen(&d);
        assert!(stuck_reopen(&d).is_empty());
        // A healthy session: every design finishes and the marker goes with the last one.
        begin_reopen(&d, &paths);
        reopen_finished(&d, "/d/one.solidcraft");
        reopen_finished(&d, "/d/two.solidcraft");
        assert!(stuck_reopen(&d).is_empty() && !d.join(REOPEN_MARKER).exists());
        // A damaged marker is ignored, not fatal.
        fs::write(d.join(REOPEN_MARKER), b"not json").unwrap();
        assert!(stuck_reopen(&d).is_empty());
        reopen_finished(&d, "/d/one.solidcraft");
        fs::remove_dir_all(&d).unwrap();
    }

    /// A leftover marker makes the next launch skip all saved tabs. Match each finished
    /// design by its path even if the spelling changed while opening it (#27594).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reopen_guard_clears_equivalent_paths_without_looking_up_the_design() {
        let d = dir("reopen-paths");
        #[cfg(windows)]
        let (saved, finished, other) = (r"D:\company\part.sc", "d:/company/part.sc", "D:/company/Part.sc");
        #[cfg(not(windows))]
        let (saved, finished, other) = ("./company/part.sc", "company/part.sc", "company/Part.sc");
        begin_reopen(&d, &[saved.into(), finished.into(), other.into()]);

        let calls = solidcraft_io::vfs::file_calls();
        reopen_finished(&d, finished);
        assert_eq!(solidcraft_io::vfs::file_calls(), calls);
        assert_eq!(stuck_reopen(&d), vec![other.to_string()], "file name case still matters");
        reopen_finished(&d, other);
        assert!(!d.join(REOPEN_MARKER).exists());
        fs::remove_dir_all(&d).unwrap();
    }

    /// #25571: startup recovery cleanup removes only unheld SolidCraft-owned lock files and
    /// leaves unrelated `.lock` files (including empty files, foreign payloads, and symlinks)
    /// untouched.
    #[test]
    fn startup_cleanup_leaves_unrecognized_lock_files_untouched() {
        let d = dir("foreign-locks");
        fs::create_dir_all(&d).unwrap();

        let foreign_text = d.join("other-tool.lock");
        fs::write(&foreign_text, b"other-tool pid=42\n").unwrap();
        let foreign_empty = d.join("empty-tool.lock");
        fs::write(&foreign_empty, b"").unwrap();
        let foreign_numeric = d.join("1700000000-42-0.lock");
        fs::write(&foreign_numeric, b"foreign numeric lock").unwrap();
        let foreign_numeric_empty = d.join("1700000000-42-1.lock");
        fs::write(&foreign_numeric_empty, b"").unwrap();
        let foreign_marked_name = d.join("not-a-recovery-id.lock");
        fs::write(&foreign_marked_name, LOCK_MARKER).unwrap();

        #[cfg(unix)]
        let (symlink_target, symlink_lock) = {
            let target = d.join("target.txt");
            fs::write(&target, LOCK_MARKER).unwrap();
            let link = d.join("1700000000-42-2.lock");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            (target, link)
        };

        // Keep one live session holding its lock, and simulate another session that exited
        // without unsaved changes, leaving a stale owned lock behind.
        let live = Autosaver::new(&d, Duration::ZERO).unwrap();
        let live_lock = file(&d, &live.id, "lock");

        let stale = Autosaver::new(&d, Duration::ZERO).unwrap();
        let stale_lock = file(&d, &stale.id, "lock");
        drop(stale);
        assert!(stale_lock.is_file());

        // Starting another Autosaver sweeps only the stale SolidCraft-owned lock.
        let next = Autosaver::new(&d, Duration::ZERO).unwrap();
        assert!(!stale_lock.exists(), "stale SolidCraft lock should be removed");
        assert!(live_lock.is_file(), "live SolidCraft lock must remain");
        assert_eq!(fs::read(&foreign_text).unwrap(), b"other-tool pid=42\n");
        assert_eq!(fs::read(&foreign_empty).unwrap(), b"");
        assert_eq!(fs::read(&foreign_numeric).unwrap(), b"foreign numeric lock");
        assert_eq!(fs::read(&foreign_numeric_empty).unwrap(), b"");
        assert_eq!(fs::read(&foreign_marked_name).unwrap(), LOCK_MARKER);
        #[cfg(unix)]
        {
            assert!(fs::symlink_metadata(&symlink_lock).is_ok(), "symlink lock must remain");
            assert_eq!(fs::read(&symlink_target).unwrap(), LOCK_MARKER);
        }

        next.discard();
        live.discard();
        fs::remove_dir_all(&d).unwrap();
    }

    /// A session whose design holds one import of `step` (not evaluated: an autosave never is).
    fn with_import(step: &str) -> Session {
        let mut doc = Document::new("Reuse");
        let kind = solidcraft_doc::FeatureKind::Import {
            file: "large.step".into(),
            step: step.to_owned().into(),
            components: Vec::new(),
            skip: Vec::new(),
            records: None,
            body_index: None,
        };
        doc.add_feature(kind, None).unwrap();
        Session { doc: Arc::new(doc), ..Default::default() }
    }

    /// An edit: the design under another name.
    fn renamed(s: &mut Session, name: String) {
        let mut doc = (*s.doc).clone();
        doc.name = name;
        s.doc = Arc::new(doc);
    }

    /// A copy after the first copies an import's STEP from the copy it replaces instead of
    /// deflating it again, and writes the same bytes as a copy with nothing to copy from (#29329);
    /// a damaged copy is not copied from.
    #[test]
    fn an_autosave_copies_an_unchanged_import_from_the_copy_it_replaces() {
        use std::io::{Cursor, Write as _};
        let step: String = (0..4000).map(|i| format!("#{i}=CARTESIAN_POINT('',({}.{},{}.5,0.));\n", i % 97, i % 13, i % 31)).collect();
        let stored = |bytes: &[u8]| {
            let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            let name = archive.file_names().map(|n| n.unwrap().into_owned()).find(|n| n.ends_with(".step")).unwrap();
            archive.by_name(&name).unwrap().compressed_size()
        };
        // The same copy with its STEP deflated at another level.
        let recompressed = |bytes: &[u8]| {
            let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
            let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for i in 0..source.len() {
                let entry = source.by_index_raw(i).unwrap();
                let name = entry.name().unwrap().into_owned();
                if !name.ends_with(".step") {
                    out.raw_copy_file(entry).unwrap();
                    continue;
                }
                drop(entry);
                let level9 = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(9));
                out.start_file(name, level9).unwrap();
                out.write_all(step.as_bytes()).unwrap();
            }
            out.finish().unwrap().into_inner()
        };
        let d = dir("reuse");
        let mut s = with_import(&step);
        // `kept` keeps the copy it replaces; `fresh` has its copy removed before each one.
        let mut kept = Autosaver::new(&d, Duration::ZERO).unwrap();
        let mut fresh = Autosaver::new(&d, Duration::ZERO).unwrap();
        let (kept_path, fresh_path) = (file(&d, &kept.id, solidcraft_io::DESIGN_EXT), file(&d, &fresh.id, solidcraft_io::DESIGN_EXT));
        for (round, case) in ["first", "kept", "damaged", "planted"].into_iter().enumerate() {
            renamed(&mut s, format!("Reuse {round}"));
            let _ = fs::remove_file(&fresh_path);
            let planted = match case {
                "damaged" => {
                    fs::write(&kept_path, b"PK\x03\x04 cut short").unwrap();
                    None
                }
                "planted" => {
                    let planted = recompressed(&fs::read(&kept_path).unwrap());
                    fs::write(&kept_path, &planted).unwrap();
                    Some(planted)
                }
                _ => None,
            };
            assert!(kept.save(&s).unwrap() && fresh.save(&s).unwrap(), "{case}");
            let (k, f) = (fs::read(&kept_path).unwrap(), fs::read(&fresh_path).unwrap());
            match planted {
                None => assert_eq!(k, f, "{case}: the same bytes as a copy with nothing to copy from"),
                Some(planted) => {
                    assert_ne!(stored(&planted), stored(&f), "the planted part is stored otherwise");
                    assert_eq!(stored(&k), stored(&planted), "the part was copied from the copy it replaced");
                    let read = |bytes: &[u8]| solidcraft_io::read_recovery_container(bytes).unwrap();
                    assert_eq!(read(&k), read(&f), "and it reads back as the same design");
                }
            }
        }
        kept.discard();
        fresh.discard();
        let _ = fs::remove_dir_all(&d);
        // A host with its own storage (the web app) passes the earlier copy itself.
        let fresh = capture_bytes(&s).unwrap();
        let planted = recompressed(&fresh);
        assert_ne!(stored(&planted), stored(&fresh), "the planted part is stored otherwise");
        let reused = capture_bytes_reusing(&s, Some(&planted)).unwrap();
        assert_eq!(stored(&reused), stored(&planted), "the part was copied from the earlier copy");
        for previous in [&fresh[..], &fresh[..fresh.len() / 2], b"PK\x03\x04 cut short", b""] {
            assert_eq!(capture_bytes_reusing(&s, Some(previous)).unwrap(), fresh, "the same bytes as with nothing to copy from");
        }
        assert!(holds_import(&s.doc) && !holds_import(&Document::new("Empty")));
    }

    /// One timed copy: `remove` takes away the copy it replaces first (each copy before #29329).
    fn timed_copy(a: &mut Autosaver, s: &Session, remove: Option<&Path>) -> f64 {
        if let Some(path) = remove {
            let _ = fs::remove_file(path);
        }
        let began = Instant::now();
        assert!(a.save(s).unwrap());
        began.elapsed().as_secs_f64() * 1e3
    }

    /// Wall time of a recovery copy of a design holding a large import, alternated in one process:
    /// with the copy it replaces to copy the STEP from (this change), and without it (every copy
    /// before). `SOLIDCRAFT_BENCH_STEP=<file.step> cargo test --profile profiling -p solidcraft-engine
    /// --lib recovery::tests::bench_recovery_copy_of_a_large_import -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_recovery_copy_of_a_large_import() {
        use sha2::{Digest, Sha256};
        let Some(step) = std::env::var_os("SOLIDCRAFT_BENCH_STEP") else {
            println!("RECOVERY_COPY skipped: SOLIDCRAFT_BENCH_STEP is not set");
            return;
        };
        let step = fs::read_to_string(step).unwrap();
        let sha = |path: &Path| Sha256::digest(fs::read(path).unwrap()).iter().map(|b| format!("{b:02x}")).collect::<String>();
        let d = dir("bench");
        let mut s = with_import(&step);
        drop(step);
        let mut before = Autosaver::new(&d, Duration::ZERO).unwrap();
        let mut after = Autosaver::new(&d, Duration::ZERO).unwrap();
        let (before_path, after_path) = (file(&d, &before.id, solidcraft_io::DESIGN_EXT), file(&d, &after.id, solidcraft_io::DESIGN_EXT));
        let (mut before_ms, mut after_ms) = (Vec::new(), Vec::new());
        // Round 0 writes `after`'s first copy (nothing to copy from yet); rounds 1..=5 are timed.
        for round in 0..=5 {
            renamed(&mut s, format!("Bench {round}"));
            let (b, a) = if round % 2 == 0 {
                let b = timed_copy(&mut before, &s, Some(&before_path));
                (b, timed_copy(&mut after, &s, None))
            } else {
                let a = timed_copy(&mut after, &s, None);
                (timed_copy(&mut before, &s, Some(&before_path)), a)
            };
            let (bs, a_s) = (sha(&before_path), sha(&after_path));
            println!("RECOVERY_COPY round {round}: without the previous copy {b:.1} ms, with it {a:.1} ms; sha256 {bs} / {a_s}");
            assert_eq!(bs, a_s, "round {round}: the same copy");
            if round > 0 {
                before_ms.push(b);
                after_ms.push(a);
            }
        }
        let summary = |ms: &mut [f64]| {
            ms.sort_by(f64::total_cmp);
            format!("{:.1} ms ({:.1}-{:.1})", ms[ms.len() / 2], ms[0], ms[ms.len() - 1])
        };
        println!("RECOVERY_COPY copy size {} bytes", fs::metadata(&after_path).unwrap().len());
        println!("RECOVERY_COPY median (range), 5 runs: without {}, with {}", summary(before_ms.as_mut_slice()), summary(after_ms.as_mut_slice()));
        before.discard();
        after.discard();
        let _ = fs::remove_dir_all(&d);
    }
}
