//! Files in the browser. Designs are kept in the origin private file system (OPFS): read into
//! the engine's in-memory files (`solidcraft_engine::io::vfs`) at start, written back whenever a
//! command writes one. Files come in from the computer through a file picker (the File System
//! Access API where the browser has it, an `<input type=file>` otherwise) or a drop on the page,
//! and go out as downloads (exports, and "Download design"). Where the File System Access API
//! exists a design also lives on the computer's disk, saved and opened through the browser's file
//! dialogs (`disk.rs`). An autosave of unsaved work is kept in OPFS and offered again after a
//! reload or a crash. With "keep unsaved work in this browser" on, each open design's unsaved
//! changes are kept there instead, one copy per design (`keep.rs`, #10220).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};

use js_sys::{Array, Function, Object, Reflect, Uint8Array};
use solidcraft_engine::io::vfs;

use crate::disk::{self, LEGACY_RECOVERY, RECOVERY, RECOVERY_META};
use crate::keep;
use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    FileList, FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetDirectoryOptions, FileSystemGetFileOptions, FileSystemWritableFileStream,
};

/// Where OPFS files appear to the engine.
pub const OPFS: &str = disk::OPFS_PREFIX;
/// Paths written here are handed to the user as downloads.
pub const DOWNLOADS: &str = disk::DOWNLOADS_PREFIX;
/// Files brought in from the computer.
pub const UPLOAD: &str = disk::UPLOAD_PREFIX;
/// A kept copy includes both the document and its unfinished Form revision.
pub type KeptRevision = (u64, Option<solidcraft_engine::recovery::FormRevision>);

/// What to do with a file brought in from the computer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Intent {
    /// Open it (a design, or STEP/mesh as a new design).
    Open,
    /// Add its bodies to the open design (STEP, 3MF, STL).
    Insert,
    /// Import it as a theme: it was dropped on Preferences' Import tile (#8226).
    Theme,
    /// Open a design from the computer under the storage path it was given ([`keep_arrival`]).
    Kept,
}

/// A stored design, as the file panel lists it.
#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    /// Last written (ms since 1970; 0 when unknown).
    pub modified: f64,
}

/// State shared between the async browser calls and the app's frames.
#[derive(Default)]
pub struct Files {
    pub entries: RefCell<Vec<Entry>>,
    /// Files read from the computer: (name, bytes, what to do).
    pub incoming: RefCell<Vec<(String, Vec<u8>, Intent)>>,
    /// Designs opened from the computer's disk: their paths in the engine's files.
    pub opened: RefCell<Vec<String>>,
    /// The ids of the files remembered from earlier sessions (see `disk::restore`).
    pub disk_known: RefCell<std::collections::HashSet<String>>,
    /// Recent designs whose file is gone: to drop from the recent list.
    pub gone: RefCell<Vec<String>>,
    /// Recent designs on the computer that are another, newer entry's file: (that entry, this
    /// one), to drop this one from the recent list (#23033).
    pub same_file: RefCell<Vec<(String, String)>>,
    /// Disk designs whose last write failed: they are not saved.
    pub unsaved: RefCell<Vec<String>>,
    /// Messages for the status line (errors and confirmations).
    pub messages: RefCell<Vec<(String, bool)>>,
    /// Mobile downloads waiting for their browser-storage acknowledgment, never a guessed save.
    design_downloads: RefCell<Vec<DesignDownload>>,
    /// The last download message said that no copy could be kept: the next waits until it's closed.
    download_unkept: Cell<bool>,
    /// The stored designs are loaded (the app may open them).
    pub ready: Cell<bool>,
    /// The file panel is open.
    pub panel: Cell<bool>,
    /// An autosave left by an earlier session: its design's name and file.
    pub recovery: RefCell<Option<(String, Option<String>)>>,
    /// This page began an autosave, which may still be writing when the page leaves.
    pub autosave_owned: Cell<bool>,
    /// The page was hidden while an autosave was being written: what changed since that began has
    /// to be written after it.
    pub autosave_stale: Cell<bool>,
    /// Brings the autosave up to date without a frame, as when the page is hidden.
    pub autosave_again: RefCell<Option<Rc<dyn Fn()>>>,
    /// The current explicit opt-out of offering recovery after a non-cached departure.
    pub suppress_recovery_after_leave: Cell<bool>,
    /// The app's context, to wake it when a browser call finishes.
    pub ctx: RefCell<Option<egui::Context>>,
    /// This page's id: the copies it keeps are named after it (`keep::entry_id`).
    pub keep_page: RefCell<String>,
    /// Kept copies stored by this page, and the design revision each holds once its write ended.
    pub kept: RefCell<std::collections::HashMap<String, Option<KeptRevision>>>,
    /// Kept copies being written or removed now (one browser call at a time per copy).
    pub keeping: RefCell<std::collections::HashSet<String>>,
    /// When (ms) the last write of a copy failed, to wait before trying again (`keep::may_write`).
    pub kept_failed: RefCell<std::collections::HashMap<String, f64>>,
    /// The last autosave or kept copy of a design with an import, for the next to copy the import from.
    last_copy: RefCell<Option<Rc<Vec<u8>>>>,
    /// Copies earlier pages left, newer than their design's last save: offered at start.
    pub keep_offered: RefCell<Vec<keep::Entry>>,
    /// Renames whose copy is not stored yet, as (old name, new name): both names are held until
    /// it is (`disk::rename_waits`, `disk::save_waits`).
    renaming: RefCell<Vec<(String, String)>>,
    /// Only one browser write at a time. Each prepared save retains its own acknowledgment.
    writes: RefCell<VecDeque<Write>>,
    writing: Cell<bool>,
    /// The paths of the writes queued or under way.
    pending: RefCell<Vec<String>>,
    /// Files from the computer being read now ([`Reading`]).
    reading: Cell<usize>,
    /// [`vfs::changes`] when [`let_go_of_passing`] last looked.
    passing_checked: Cell<u64>,
}

pub type SaveOutcome = Result<(), String>;

struct DesignDownload {
    name: String,
    /// Exactly the File passed to canShare; retained for the later notice-button click.
    share: Option<Object>,
    stored: Result<(), String>,
    writing: Option<Receiver<SaveOutcome>>,
    /// Why the browser refused to share the file. The message then offers it again.
    refused: Option<String>,
}

struct Write {
    path: String,
    bytes: Vec<u8>,
    done: Option<(vfs::Snapshot, Sender<SaveOutcome>)>,
    /// A renamed design's old name: removed once this write of its copy is stored, never before.
    replaces: Option<String>,
}

impl Files {
    pub fn say(&self, text: impl Into<String>, error: bool) {
        self.messages.borrow_mut().push((text.into(), error));
        self.wake();
    }

    /// Writing the design at disk `path` failed: say so, and take its "saved" back.
    pub fn failed_disk(&self, path: &str, error: &str) {
        self.unsaved.borrow_mut().push(path.to_string());
        self.say(format!("Not saved to your computer: {error}"), true);
    }

    /// Whether a file is stored at `path`, or is about to be: a save reaches the engine's files
    /// only once the browser has it.
    pub fn taken(&self, path: &str) -> bool {
        vfs::exists(path) || self.pending.borrow().iter().any(|p| p == path)
    }

    /// A file arrived from the computer.
    fn arrive(&self, name: String, bytes: Vec<u8>, intent: Intent) {
        self.incoming.borrow_mut().push((name, bytes, intent));
        self.wake();
    }

    /// The autosave's write or deletion is over. Run a frame, which looks at the result; a page
    /// hidden while it ran has no more frames, so what changed since it began is written from here.
    fn autosave_ended(&self) {
        self.wake();
        let again = self.autosave_again.borrow().clone().filter(|_| self.autosave_stale.take());
        if let Some(again) = again {
            again();
        }
    }

    /// Run a frame (the app sleeps until something happens).
    pub fn wake(&self) {
        if let Some(c) = self.ctx.borrow().as_ref() {
            c.request_repaint();
        }
    }
}

thread_local! {
    /// The private file system isn't there (an insecure page: http on a network address, or an
    /// old browser): designs are kept in local storage instead.
    static LOCAL: Cell<bool> = const { Cell::new(false) };
}

/// Local storage keys of stored files (under the channel's name, see `channel.rs`).
const LOCAL_PREFIX: &str = "solidcraft.file.";

fn local() -> Result<web_sys::Storage, String> {
    web_sys::window().and_then(|w| w.local_storage().ok().flatten()).ok_or_else(|| "this browser keeps no local storage".to_string())
}

/// Text as is, anything else as hex (local storage holds strings).
fn encode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(t) => format!("t{t}"),
        Err(_) => {
            let mut s = String::with_capacity(bytes.len() * 2 + 1);
            s.push('x');
            for b in bytes {
                s.push_str(&format!("{b:02x}"));
            }
            s
        }
    }
}

fn decode(s: &str) -> Vec<u8> {
    if let Some(t) = s.strip_prefix('t') {
        return t.as_bytes().to_vec();
    }
    let h = s.strip_prefix('x').unwrap_or("");
    (0..h.len() / 2).filter_map(|i| h.get(2 * i..2 * i + 2).and_then(|x| u8::from_str_radix(x, 16).ok())).collect()
}

/// Is the browser's storage local storage (no OPFS here)?
pub fn local_only() -> bool {
    LOCAL.with(Cell::get)
}

pub(crate) fn err(e: JsValue) -> String {
    e.as_string().or_else(|| Reflect::get(&e, &"message".into()).ok().and_then(|m| m.as_string())).unwrap_or_else(|| format!("{e:?}"))
}

/// The browser's storage manager: missing on insecure pages (http on a network address) and in
/// old browsers, where calling into it would throw.
fn storage_manager() -> Option<web_sys::StorageManager> {
    let nav = web_sys::window()?.navigator();
    let sm = Reflect::get(&nav, &"storage".into()).ok().filter(|v| v.is_object())?;
    Some(sm.unchecked_into())
}

/// Does the storage manager have `method`?
fn has(sm: &web_sys::StorageManager, method: &str) -> bool {
    Reflect::get(sm, &method.into()).is_ok_and(|f| f.is_function())
}

async fn root() -> Result<FileSystemDirectoryHandle, String> {
    let sm = storage_manager().filter(|sm| has(sm, "getDirectory")).ok_or("this page has no private file storage (it needs https or localhost)")?;
    let dir = JsFuture::from(sm.get_directory()).await.map_err(err)?;
    let dir = dir.dyn_into::<FileSystemDirectoryHandle>().map_err(|_| "this browser has no private file storage (OPFS)".to_string())?;
    // Stable keeps its files in the root, where they have always been; a pre-release channel has a folder of its own.
    match crate::channel::current() {
        "" => Ok(dir),
        channel => {
            let opts = FileSystemGetDirectoryOptions::new();
            opts.set_create(true);
            let sub = JsFuture::from(dir.get_directory_handle_with_options(&format!("channel-{channel}"), &opts)).await.map_err(err)?;
            sub.dyn_into::<FileSystemDirectoryHandle>().map_err(|_| "not a folder".to_string())
        }
    }
}

pub(crate) async fn read_handle(h: &FileSystemFileHandle) -> Result<Vec<u8>, String> {
    let file: web_sys::File = JsFuture::from(h.get_file()).await.map_err(err)?.dyn_into().map_err(|_| "not a file".to_string())?;
    blob_bytes(&file).await
}

async fn blob_bytes(b: &web_sys::Blob) -> Result<Vec<u8>, String> {
    let buf = JsFuture::from(b.array_buffer()).await.map_err(err)?;
    Ok(Uint8Array::new(&buf).to_vec())
}

async fn file_handle(dir: &FileSystemDirectoryHandle, name: &str, create: bool) -> Result<FileSystemFileHandle, String> {
    let opts = FileSystemGetFileOptions::new();
    opts.set_create(create);
    JsFuture::from(dir.get_file_handle_with_options(name, &opts)).await.map_err(err)?.dyn_into().map_err(|_| "not a file".to_string())
}

// Direct-mapped slots cap disk use at 512 MiB per channel. The directory is
// separate from user files, so startup never loads cache data into the VFS.
pub(crate) const MESH_SLOTS: usize = 128;
pub(crate) const MESH_FILE_LIMIT: usize = 4 * 1024 * 1024;
async fn mesh_file(slot: usize, create: bool) -> Result<FileSystemFileHandle, String> {
    if !(1..=MESH_SLOTS).contains(&slot) {
        return Err("invalid mesh slot".into());
    }
    let opts = FileSystemGetDirectoryOptions::new();
    opts.set_create(create);
    let dir: FileSystemDirectoryHandle =
        JsFuture::from(root().await?.get_directory_handle_with_options("display-cache", &opts)).await.map_err(err)?.dyn_into().map_err(err)?;
    file_handle(&dir, &slot.to_string(), create).await
}
pub(crate) async fn load_mesh(slot: usize) -> Result<Vec<u8>, String> {
    let file: web_sys::File = JsFuture::from(mesh_file(slot, false).await?.get_file()).await.map_err(err)?.dyn_into().map_err(err)?;
    if file.size() > MESH_FILE_LIMIT as f64 {
        return Err("mesh cache entry too large".into());
    }
    blob_bytes(&file).await
}
pub(crate) async fn store_mesh(slot: usize, data: &[u8]) -> Result<(), String> {
    if data.len() > MESH_FILE_LIMIT {
        return Err("mesh cache entry too large".into());
    }
    write_handle(&mesh_file(slot, true).await?, data).await
}

async fn write_file(name: &str, bytes: &[u8]) -> Result<(), String> {
    if local_only() {
        return local()?
            .set_item(&crate::channel::key(&format!("{LOCAL_PREFIX}{name}")), &encode(bytes))
            .map_err(|e| format!("local storage is full or blocked: {}", err(e)));
    }
    let dir = root().await?;
    let h = file_handle(&dir, name, true).await?;
    write_handle(&h, bytes).await
}

/// Write a browser file and abort its writable stream if writing or closing fails.
/// Both private storage and files picked from the computer use this path.
pub(crate) async fn write_handle(h: &FileSystemFileHandle, bytes: &[u8]) -> Result<(), String> {
    let w: FileSystemWritableFileStream =
        JsFuture::from(h.create_writable()).await.map_err(err)?.dyn_into().map_err(|_| "no writable stream".to_string())?;
    let result = async {
        // A `&[u8]` reaches JavaScript as a view into wasm memory, and WebKit writes a view's
        // whole buffer, whatever its offset and length. Hand it a copy that is exactly these bytes.
        let own = Uint8Array::from(bytes);
        JsFuture::from(w.write_with_js_u8_array(&own).map_err(err)?).await.map_err(err)?;
        JsFuture::from(w.close()).await.map_err(err)?;
        Ok(())
    }
    .await;
    if result.is_err() {
        // Release the browser's temporary file if possible. Keep the original
        // write/close error even when abort itself fails.
        let _ = JsFuture::from(w.abort()).await;
    }
    result
}

async fn read_file(name: &str) -> Result<Vec<u8>, String> {
    if local_only() {
        let text = local()?.get_item(&crate::channel::key(&format!("{LOCAL_PREFIX}{name}"))).map_err(err)?;
        return text.map(|text| decode(&text)).ok_or_else(|| "no such file".to_string());
    }
    read_handle(&file_handle(&root().await?, name, false).await?).await
}

async fn remove_file(name: &str) -> Result<(), String> {
    if local_only() {
        let st = local()?;
        return st.remove_item(&crate::channel::key(&format!("{LOCAL_PREFIX}{name}"))).map_err(err);
    }
    let dir = root().await?;
    if let Err(error) = JsFuture::from(dir.remove_entry(name)).await
        && Reflect::get(&error, &"name".into()).ok().and_then(|name| name.as_string()).as_deref() != Some("NotFoundError")
    {
        return Err(err(error));
    }
    Ok(())
}

/// Every stored file in local storage.
fn read_local() -> Result<Vec<(String, Vec<u8>, f64)>, String> {
    let st = local()?;
    let mut out = Vec::new();
    for i in 0..st.length().unwrap_or(0).min(10_000) {
        let Some(k) = st.key(i).ok().flatten() else { continue };
        let own = crate::channel::key(LOCAL_PREFIX);
        let Some(name) = k.strip_prefix(own.as_str()) else { continue };
        if let Some(v) = st.get_item(&k).ok().flatten() {
            out.push((name.to_string(), decode(&v), 0.0));
        }
    }
    Ok(out)
}

/// Every stored file: (name, bytes). Without OPFS, local storage takes over from here on.
async fn read_all() -> Result<Vec<(String, Vec<u8>, f64)>, String> {
    let dir = match root().await {
        Ok(d) => d,
        Err(e) => {
            log::warn!("no OPFS ({e}): designs go to local storage");
            LOCAL.with(|l| l.set(true));
            return read_local();
        }
    };
    let iter: JsValue = dir.values().into();
    let next: Function = Reflect::get(&iter, &"next".into()).map_err(err)?.dyn_into().map_err(|_| "no iterator".to_string())?;
    let mut out = Vec::new();
    for _ in 0..10_000 {
        let step = JsFuture::from(js_sys::Promise::resolve(&next.call0(&iter).map_err(err)?)).await.map_err(err)?;
        if Reflect::get(&step, &"done".into()).ok().and_then(|d| d.as_bool()).unwrap_or(true) {
            break;
        }
        let Ok(h) = Reflect::get(&step, &"value".into()).map_err(err)?.dyn_into::<FileSystemFileHandle>() else { continue };
        let file =
            match JsFuture::from(h.get_file()).await.map_err(err).and_then(|f| f.dyn_into::<web_sys::File>().map_err(|_| "not a file".to_string())) {
                Ok(f) => f,
                Err(e) => {
                    log::warn!("{}: {e}", h.name());
                    continue;
                }
            };
        match blob_bytes(&file).await {
            Ok(b) => out.push((h.name(), b, file.last_modified())),
            Err(e) => log::warn!("{}: {e}", h.name()),
        }
    }
    Ok(out)
}

/// Ask the browser to keep the storage (not evict it under pressure), then load every stored
/// file into the engine's files.
pub fn start(files: &Rc<Files>, suppress_recovery_after_leave: bool) {
    // Checked as a command writes, not in `flush`: by then the command has answered that it wrote,
    // and the recovery copy waiting in the engine's files is gone (#35267).
    vfs::set_write_refusal(disk::own_file_refusal);
    files.suppress_recovery_after_leave.set(suppress_recovery_after_leave);
    if let Some(sm) = storage_manager().filter(|sm| has(sm, "persist"))
        && let Ok(p) = sm.persist()
    {
        spawn_local(async move {
            let _ = JsFuture::from(p).await;
        });
    }
    let page = keep::page_id(js_sys::Date::now(), js_sys::Math::random());
    let previous = remember_page(&page);
    let reload_owner = reloaded().then_some(previous).flatten();
    if let Some(owner) = reload_owner.as_deref() {
        clear_left_owner(owner);
    }
    hold_page_lock(&page);
    *files.keep_page.borrow_mut() = page;
    let files = files.clone();
    spawn_local(async move {
        match disk::known_ids().await {
            Ok(ids) => files.disk_known.borrow_mut().extend(ids),
            Err(e) => log::info!("no remembered files: {e}"),
        }
        match read_all().await {
            Ok(all) => {
                if local_only() {
                    files.say("This page can't use the browser's file storage (it needs https or localhost): designs are kept in local storage, a few MB at most.", false);
                }
                let mut entries = Vec::new();
                let kept = kept_copies(&all);
                let meta = all
                    .iter()
                    .find(|(name, _, _)| name == RECOVERY_META)
                    .and_then(|(_, bytes, _)| serde_json::from_slice::<serde_json::Value>(bytes).ok());
                let payload = all.iter().find(|(name, _, _)| name == RECOVERY).map(|(_, bytes, _)| bytes.as_slice());
                let given_up = match (meta.as_ref(), payload) {
                    (Some(meta), Some(bytes)) => {
                        let left = crate::recovery_owner(meta).filter(|owner| was_left(owner));
                        crate::autosave_given_up(meta, bytes, left, reload_owner.as_deref(), files.suppress_recovery_after_leave.get())
                    }
                    _ => false,
                };
                let has_recovery = all.iter().any(|(n, _, _)| n == RECOVERY);
                let legacy = (!has_recovery).then(|| LEGACY_RECOVERY.into_iter().find(|l| all.iter().any(|(n, _, _)| n == l))).flatten();
                for (name, bytes, modified) in all {
                    if LEGACY_RECOVERY.contains(&name.as_str()) {
                        if legacy == Some(name.as_str()) {
                            vfs::insert(&format!("{OPFS}{RECOVERY}"), bytes);
                        }
                        continue;
                    }
                    if name == RECOVERY_META {
                        let meta: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
                        let n = meta["name"].as_str().unwrap_or("Untitled").to_string();
                        *files.recovery.borrow_mut() = Some((n, meta["path"].as_str().map(str::to_string)));
                        continue;
                    }
                    if name != RECOVERY && keep::parse_name(&name).is_none() {
                        entries.push(Entry { name: name.clone(), size: bytes.len() as u64, modified });
                    }
                    vfs::insert(&format!("{OPFS}{name}"), bytes);
                }
                entries.sort_by_key(|a| a.name.to_lowercase());
                *files.entries.borrow_mut() = entries;
                // An autosave without its design file is nothing to recover.
                if !vfs::exists(&format!("{OPFS}{RECOVERY}")) {
                    *files.recovery.borrow_mut() = None;
                } else if files.recovery.borrow().is_none() {
                    // The tab may have closed after publishing the archive and
                    // before writing its display metadata.
                    *files.recovery.borrow_mut() = Some(("Untitled".into(), None));
                }
                // Do not offer work its own page intentionally left. Keep the files: another
                // tab can write shared recovery after our snapshot, so deleting here is unsafe.
                if given_up {
                    *files.recovery.borrow_mut() = None;
                }
                sort_kept(&files, kept, &live_pages().await);
            }
            Err(e) => files.say(format!("browser storage: {e}"), true),
        }
        files.ready.set(true);
        files.wake();
    });
}

/// Does the browser's storage itself hold a file at `path` now? Another tab's saves are in it,
/// but not in this tab's files.
async fn stored(path: String) -> Result<bool, String> {
    let name = path.strip_prefix(OPFS).unwrap_or(&path);
    if local_only() {
        let key = crate::channel::key(&format!("{LOCAL_PREFIX}{name}"));
        return local()?.get_item(&key).map(|v| v.is_some()).map_err(err);
    }
    match JsFuture::from(root().await?.get_file_handle(name)).await {
        Ok(_) => Ok(true),
        Err(e) => match Reflect::get(&e, &"name".into()).ok().and_then(|n| n.as_string()).as_deref() {
            Some("NotFoundError") => Ok(false),
            // A folder of that name is in the way.
            Some("TypeMismatchError") => Ok(true),
            _ => Err(err(e)),
        },
    }
}

/// The path to keep the design `name` at in the browser's storage without replacing a file
/// that is not the design's `own` ([`disk::unused_save_path`]).
pub async fn unused_save_path(files: &Files, name: &str, own: &[String]) -> Result<String, String> {
    disk::unused_save_path(name, own, |path| files.taken(path), stored).await
}

/// Give a design brought in from the computer an unused path in the browser's storage, then
/// queue it again under that path. Storage that can't be asked costs the stored copy, never the
/// open: the design then opens from memory, and Save As is how to keep it.
pub fn keep_arrival(files: &Rc<Files>, name: String, bytes: Vec<u8>) {
    let files = files.clone();
    spawn_local(async move {
        match unused_save_path(&files, &name, &[]).await {
            Ok(path) => files.arrive(path, bytes, Intent::Kept),
            Err(e) => {
                files.say(format!("{name}: not kept in this browser: {e}"), true);
                files.arrive(format!("{UPLOAD}{name}"), bytes, Intent::Kept);
            }
        }
    });
}

/// Store what commands wrote: OPFS paths into OPFS, download paths as downloads.
pub fn flush(files: &Rc<Files>) {
    for (path, bytes) in vfs::take_writes() {
        match disk::route(&path) {
            disk::WriteTo::Opfs | disk::WriteTo::Disk => enqueue(files, Write { path, bytes, done: None, replaces: None }),
            disk::WriteTo::Download => {
                let name = path.strip_prefix(DOWNLOADS).unwrap_or(&path);
                if let Err(e) = download(name, &bytes) {
                    files.say(format!("{name}: {e}"), true);
                }
            }
            disk::WriteTo::Memory => {}
        }
    }
}

/// Let go of the oldest imports and exports once they fill more than [`disk::PASSING_BYTES`]: the
/// engine's files are the page's memory, and nothing else removes these until it is reloaded.
/// Only call this while no import reads or waits for its file. It waits itself while a file from
/// the computer is being read ([`Reading`]), and does nothing until the engine's files change.
pub fn let_go_of_passing(files: &Files) {
    if files.reading.get() > 0 || files.passing_checked.get() == vfs::changes() {
        return;
    }
    let held = [UPLOAD, DOWNLOADS]
        .into_iter()
        .flat_map(vfs::list)
        .filter(|(path, _)| disk::passes_through(path))
        .map(|(path, bytes)| (vfs::arrived(&path), path, bytes))
        .collect();
    for path in disk::passing_to_drop(held, disk::PASSING_BYTES) {
        let _ = vfs::remove(&path);
    }
    files.passing_checked.set(vfs::changes());
}

/// A file from the computer being read. A glTF file's buffers may arrive before it does, so
/// [`let_go_of_passing`] waits until every read has ended, in a file or an error.
struct Reading(Rc<Files>);

impl Reading {
    fn start(files: &Rc<Files>) -> Self {
        files.reading.set(files.reading.get().saturating_add(1));
        Self(files.clone())
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.0.reading.set(self.0.reading.get().saturating_sub(1));
        self.0.wake();
    }
}

/// A prepared Save has no effect on the engine's files or the file list until the browser
/// closes its writable stream (or local storage accepts the value).
pub fn persist_design(files: &Rc<Files>, path: String, bytes: Vec<u8>) -> Receiver<SaveOutcome> {
    let (done, reply) = std::sync::mpsc::channel();
    if let Err(error) = disk::design_save_route(&path) {
        let shown = solidcraft_ui_egui::display_user_path(&path);
        let _ = done.send(Err(format_write_error(shown, error)));
        return reply;
    }
    if let Some(why) = path.strip_prefix(OPFS).and_then(|name| disk::save_waits(&files.renaming.borrow(), name)) {
        let _ = done.send(Err(why));
        return reply;
    }
    flush(files);
    let snapshot = vfs::snapshot(&path);
    enqueue(files, Write { path, bytes, done: Some((snapshot, done)), replaces: None });
    reply
}

fn enqueue(files: &Rc<Files>, write: Write) {
    files.pending.borrow_mut().push(write.path.clone());
    files.writes.borrow_mut().push_back(write);
    if files.writing.replace(true) {
        return;
    }
    let files = files.clone();
    spawn_local(async move {
        loop {
            let write = files.writes.borrow_mut().pop_front();
            let Some(Write { path, bytes, done, replaces }) = write else { break };
            let result = match disk::route(&path) {
                disk::WriteTo::Opfs => store_opfs(&files, path.strip_prefix(OPFS).unwrap_or(&path), &bytes).await,
                disk::WriteTo::Disk => disk::write(&path, &bytes).await,
                disk::WriteTo::Download => download(path.strip_prefix(DOWNLOADS).unwrap_or(&path), &bytes),
                // Explicit virtual paths (for example an API fixture under /upload) use the
                // in-memory filesystem only. The regular Save picker never returns one.
                disk::WriteTo::Memory => Ok(()),
            };
            // A rename's original goes only once its copy is stored, and in turn with the other
            // writes: a failed copy leaves the design under its old name. The copy is the design
            // from then on, even if the old file can't be removed.
            if let (Ok(()), Some(old)) = (&result, replaces) {
                match remove_file(&old).await {
                    Ok(()) => {
                        let _ = vfs::remove(&format!("{OPFS}{old}"));
                        files.entries.borrow_mut().retain(|e| e.name != old);
                    }
                    Err(e) => files.say(format!("{old}: renamed, but the old file stays: {e}"), true),
                }
            }
            if let Some((snapshot, done)) = done {
                if result.is_ok() {
                    vfs::insert_if_unchanged(&path, snapshot, bytes);
                    // This acknowledged write supersedes any earlier write the old command
                    // queue asked the shell to mark unsaved.
                    files.unsaved.borrow_mut().retain(|failed| failed != &path);
                }
                let shown = solidcraft_ui_egui::display_user_path(&path);
                let _ = done.send(result.map_err(|e| format_write_error(shown, &e)));
            } else if let Err(e) = result {
                if disk::route(&path) == disk::WriteTo::Disk {
                    files.failed_disk(&path, &e);
                } else {
                    let shown = solidcraft_ui_egui::display_user_path(&path);
                    files.say(format_write_error(shown, &e), true);
                }
            }
            let written = files.pending.borrow().iter().position(|p| *p == path);
            if let Some(i) = written {
                files.pending.borrow_mut().remove(i);
            }
            files.wake();
        }
        files.writing.set(false);
    });
}

fn format_write_error(shown: &str, error: &str) -> String {
    if error.strip_prefix(shown).is_some_and(|rest| rest.starts_with(": ")) { error.to_string() } else { format!("{shown}: {error}") }
}

async fn store_opfs(files: &Files, name: &str, bytes: &[u8]) -> SaveOutcome {
    write_file(name, bytes).await?;
    if name != RECOVERY && name != RECOVERY_META && keep::parse_name(name).is_none() {
        let mut entries = files.entries.borrow_mut();
        entries.retain(|entry| entry.name != name);
        entries.push(Entry { name: name.to_string(), size: bytes.len() as u64, modified: js_sys::Date::now() });
        entries.sort_by_key(|entry| entry.name.to_lowercase());
    }
    Ok(())
}

/// Hand `bytes` to the user as a download named `name`.
pub fn download(name: &str, bytes: &[u8]) -> Result<(), String> {
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type("application/octet-stream");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts).map_err(err)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(err)?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a").map_err(err)?.dyn_into().map_err(|_| "no anchor".to_string())?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    // Let the browser start the download before the URL goes.
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    if let Some(w) = web_sys::window() {
        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 10_000);
    }
    Ok(())
}

fn coarse_pointer() -> bool {
    web_sys::window().and_then(|w| w.match_media("(pointer: coarse)").ok().flatten()).is_some_and(|m| m.matches())
}

/// Prepare and test the actual .sc file, not just the existence of navigator.share. Dynamic
/// methods follow the File System Access adapter's pattern and need no unstable web-sys APIs.
fn share_data(name: &str, bytes: &[u8]) -> Option<Object> {
    let nav = web_sys::window()?.navigator();
    let can_share = Reflect::get(&nav, &"canShare".into()).ok()?.dyn_into::<Function>().ok()?;
    if !Reflect::get(&nav, &"share".into()).ok()?.is_function() {
        return None;
    }
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    let file = web_sys::File::new_with_u8_array_sequence(&parts, name).ok()?;
    let files = Array::new();
    files.push(&file);
    let data = Object::new();
    Reflect::set(&data, &"files".into(), &files).ok()?;
    can_share.call1(&nav, &data).ok()?.as_bool()?.then_some(data)
}

/// File > Download design. A computer gets the download and its confirmation as ever. A touch device
/// also gets a notice with a way to get the file out: the share sheet, or, where the browser can't
/// share it, a copy under an unused name in the browser's own files.
pub fn download_design(files: &Rc<Files>, name: &str, bytes: &[u8]) -> Result<solidcraft_ui_egui::DesignDownload, String> {
    design_download(files, name, bytes, false)
}

/// Download in the file panel: its design is in the browser's files already, so no other copy is
/// made while the storage still holds these bytes.
pub fn download_stored_design(files: &Rc<Files>, name: &str, bytes: &[u8]) -> Result<solidcraft_ui_egui::DesignDownload, String> {
    design_download(files, name, bytes, true)
}

fn design_download(files: &Rc<Files>, name: &str, bytes: &[u8], kept: bool) -> Result<solidcraft_ui_egui::DesignDownload, String> {
    download(name, bytes)?;
    let coarse = coarse_pointer();
    let share = if coarse { share_data(name, bytes) } else { None };
    if disk::download_choice(coarse, share.is_some(), kept) == disk::DownloadChoice::Plain {
        return Ok(solidcraft_ui_egui::DesignDownload::Downloaded);
    }
    let notice = DesignDownload { name: name.to_string(), share, stored: Ok(()), writing: None, refused: None };
    if notice.share.is_some() {
        files.design_downloads.borrow_mut().push(notice);
        files.wake();
    } else {
        let (files, bytes) = (files.clone(), bytes.to_vec());
        spawn_local(async move {
            let mut notice = notice;
            // The list may be older than the storage: another tab can have changed the file.
            let still_kept = kept && read_file(&notice.name).await.is_ok_and(|stored| stored == bytes);
            if !still_kept {
                // Never claim or overwrite the current design's file: this is a separate copy.
                match unused_save_path(&files, &notice.name, &[]).await {
                    Ok(path) => notice.writing = Some(persist_design(&files, path, bytes)),
                    Err(error) => notice.stored = Err(error),
                }
            }
            files.design_downloads.borrow_mut().push(notice);
            files.wake();
        });
    }
    Ok(solidcraft_ui_egui::DesignDownload::Pending)
}

/// Called during the host's file tick: shows the next download's message, one at a time. A queued
/// write is not proof of persistence.
pub fn download_notices(files: &Rc<Files>, app: &mut solidcraft_ui_egui::SolveApp) {
    // Another message must not hide that a design has no copy.
    if files.download_unkept.get() && app.shows_status_action() {
        return;
    }
    // The app's own frame is over here, and its language with it.
    let _language = solidcraft_ui_text::scope(&app.preferences.language);
    let Some(notice) = next_notice(files) else { return };
    if !files.design_downloads.borrow().is_empty() {
        files.wake();
    }
    // The file window would cover the status action, particularly on a phone.
    files.panel.set(false);
    let kept = notice.stored.is_ok();
    let text: String = if let Some(error) = &notice.refused {
        solidcraft_ui_egui::tr!("web.download.share_failed", error = error).into()
    } else {
        let error = notice.stored.as_ref().err().map(String::as_str).unwrap_or_default();
        disk::download_choice(true, notice.share.is_some(), kept).text(&notice.name, error)
    };
    let failed = !kept || notice.refused.is_some();
    let files_then = files.clone();
    let action = if let Some(data) = notice.share {
        let name = notice.name;
        solidcraft_ui_egui::StatusAction {
            label: solidcraft_ui_egui::tr!("web.download.share").into(),
            activate: Box::new(move || share_design(&files_then, &name, &data)),
        }
    } else {
        solidcraft_ui_egui::StatusAction {
            label: solidcraft_ui_egui::tr!("file_menu.browser_files").into(),
            activate: Box::new(move || files_then.panel.set(true)),
        }
    };
    app.set_status_with_action(text, failed, action);
    files.download_unkept.set(!kept);
}

/// The first download whose copy, if it makes one, is stored or refused.
fn next_notice(files: &Files) -> Option<DesignDownload> {
    let mut waiting = files.design_downloads.borrow_mut();
    let ready = waiting.iter_mut().position(|notice| {
        let Some(reply) = &notice.writing else { return true };
        match reply.try_recv() {
            Ok(result) => notice.stored = result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                notice.stored = Err(solidcraft_ui_egui::tr!("web.download.storage_stopped").into());
            }
        }
        true
    })?;
    Some(waiting.remove(ready))
}

fn share_design(files: &Rc<Files>, name: &str, data: &Object) {
    // The browser opens the share sheet only from a click, and the button's click is handled in
    // this very call: share before anything is awaited.
    let started = (|| {
        let nav = web_sys::window().ok_or_else(|| JsValue::from_str("no window"))?.navigator();
        let share = Reflect::get(&nav, &"share".into())?.dyn_into::<Function>()?;
        share.call1(&nav, data)?.dyn_into::<js_sys::Promise>()
    })();
    let (files, name, data) = (files.clone(), name.to_string(), data.clone());
    match started {
        Ok(promise) => spawn_local(async move {
            if let Err(error) = JsFuture::from(promise).await {
                share_failed(&files, name, data, error);
            }
        }),
        Err(error) => share_failed(&files, name, data, error),
    }
}

/// A refused share gives its message and its button back, with the same file. A closed share sheet
/// says nothing.
fn share_failed(files: &Files, name: String, data: Object, error: JsValue) {
    let kind = Reflect::get(&error, &"name".into()).ok().and_then(|v| v.as_string()).unwrap_or_default();
    if !disk::share_cancelled(&kind) {
        let notice = DesignDownload { name, share: Some(data), stored: Ok(()), writing: None, refused: Some(err(error)) };
        files.design_downloads.borrow_mut().push(notice);
        files.wake();
    }
}

/// Open a document made in memory (`name`, of media type `kind`) in a new tab, where the browser
/// shows it with its own viewer (a PDF, to print). Refused when the browser blocks the new tab.
pub fn open_in_tab(name: &str, kind: &str, bytes: &[u8]) -> Result<(), String> {
    let window = web_sys::window().ok_or("no window")?;
    let parts = Array::new();
    parts.push(&Uint8Array::from(bytes));
    let opts = web_sys::BlobPropertyBag::new();
    opts.set_type(kind);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &opts).map_err(err)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(err)?;
    let opened = window.open_with_url_and_target(&url, "_blank").map_err(err)?;
    if opened.is_none() {
        let _ = web_sys::Url::revoke_object_url(&url);
        return Err(format!("the browser blocked a new tab for {name}: allow pop-ups for this site"));
    }
    // The tab keeps what it loaded; the URL goes once it has had time to.
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 60_000);
    Ok(())
}

/// Delete a stored design.
pub fn delete(files: &Rc<Files>, name: &str) {
    let _ = vfs::remove(&format!("{OPFS}{name}"));
    files.entries.borrow_mut().retain(|e| e.name != name);
    let (files, name) = (files.clone(), name.to_string());
    spawn_local(async move {
        if let Err(e) = remove_file(&name).await {
            files.say(format!("{name}: {e}"), true);
        }
    });
}

/// Rename a stored design: a copy under the new name, then the old one goes, but only once the
/// copy is stored (not every browser can move OPFS files). The reply says whether it was: until
/// then, and if it fails, the design keeps its old name.
pub fn rename(files: &Rc<Files>, from: &str, to: &str) -> Result<Receiver<SaveOutcome>, String> {
    let to = to.trim();
    let reserved: Vec<&str> = [RECOVERY, RECOVERY_META].into_iter().chain(LEGACY_RECOVERY).collect();
    if let Some(why) = disk::stored_name_refusal(to, &reserved) {
        return Err(why);
    }
    if let Some(why) = disk::rename_kind_refusal(from, to) {
        return Err(why);
    }
    if let Some(why) = disk::rename_waits(&files.renaming.borrow(), from, to) {
        return Err(why);
    }
    if vfs::exists(&format!("{OPFS}{to}")) || files.entries.borrow().iter().any(|e| e.name == to) {
        return Err(format!("there is already a file named {to}"));
    }
    let bytes = vfs::read(&format!("{OPFS}{from}"), solidcraft_engine::io::MAX_DESIGN_BYTES).map_err(|e| e.to_string())?;
    let (done, reply) = std::sync::mpsc::channel();
    // What commands wrote before the rename is stored first.
    flush(files);
    let path = format!("{OPFS}{to}");
    let snapshot = vfs::snapshot(&path);
    // Both names are held until the app has followed the rename (`rename_settled`).
    files.renaming.borrow_mut().push((from.to_string(), to.to_string()));
    enqueue(files, Write { path, bytes, done: Some((snapshot, done)), replaces: Some(from.to_string()) });
    Ok(reply)
}

/// A rename of `from` is over (its copy stored or not) and the app has followed it: its two names
/// may be renamed and saved again.
pub fn rename_settled(files: &Files, from: &str) {
    files.renaming.borrow_mut().retain(|(old, _)| old != from);
}

/// The recovery copy of `session`. This runs between two frames, so an unchanged import is copied
/// from the last copy instead of being deflated again (#34533).
pub fn recovery_copy(files: &Files, session: &solidcraft_engine::Session) -> solidcraft_engine::Result<Rc<Vec<u8>>> {
    use solidcraft_engine::recovery;
    let last = files.last_copy.take();
    let bytes = Rc::new(recovery::capture_bytes_reusing(session, last.as_ref().map(|bytes| bytes.as_slice()))?);
    if recovery::holds_import(&session.doc) {
        files.last_copy.replace(Some(bytes.clone()));
    }
    Ok(bytes)
}

/// Keep (or drop) the autosave of the open design. A previous asynchronous
/// replacement must finish before the shell requests a later write or deletion.
pub fn autosave(files: &Rc<Files>, session: Option<&solidcraft_engine::Session>, finished: std::sync::mpsc::Sender<bool>) {
    let files = files.clone();
    match session {
        Some(session) => {
            let bytes = match recovery_copy(&files, session) {
                Ok(bytes) => bytes,
                Err(e) => {
                    files.say(format!("autosave: {e}"), true);
                    let _ = finished.send(false);
                    return;
                }
            };
            let stamp = js_sys::Date::now();
            files.autosave_owned.set(true);
            let meta = serde_json::json!({
                "name": session.doc.name, "path": session.path, "saved_at": stamp,
                "recovery_owner": files.keep_page.borrow().as_str(),
                "recovery_sha256": crate::recovery_digest(&bytes),
            })
            .to_string();
            spawn_local(async move {
                let r = async {
                    write_file(RECOVERY, &bytes).await?;
                    write_file(RECOVERY_META, meta.as_bytes()).await
                };
                let result = r.await;
                let _ = finished.send(result.is_ok());
                if let Err(e) = result {
                    files.say(format!("autosave: {e}"), true);
                }
                files.autosave_ended();
            });
        }
        None => {
            // A backup this page began may have been replaced since by another tab's: that one is
            // not this page's to take away. One it recovered or the user gave up goes, whoever
            // wrote it.
            let page = files.autosave_owned.get().then(|| files.keep_page.borrow().clone());
            files.last_copy.take();
            spawn_local(async move {
                if let Some(page) = page
                    && read_file(RECOVERY_META).await.is_ok_and(|meta| crate::autosave_of_another_page(&meta, &page))
                {
                    files.autosave_owned.set(false);
                    let _ = finished.send(true);
                    files.autosave_ended();
                    return;
                }
                let mut deleted = true;
                for name in [RECOVERY, RECOVERY_META].into_iter().chain(LEGACY_RECOVERY) {
                    if let Err(error) = remove_file(name).await {
                        deleted = false;
                        files.say(format!("autosave: {error}"), true);
                    }
                }
                if deleted {
                    files.autosave_owned.set(false);
                    let _ = vfs::remove(&format!("{OPFS}{RECOVERY}"));
                }
                let _ = finished.send(deleted);
                files.autosave_ended();
            });
        }
    }
}

/// Fixed journal slots keep Leave intents bounded and separate between release channels.
/// Each value is an exact page owner; a collision can only cause an extra recovery prompt.
fn left_key(slot: usize) -> String {
    crate::channel::key(&format!("solidcraft.recovery.left.{slot}"))
}

/// The page is going away without the browser's back/forward cache. Only an explicit recovery
/// opt-out permits a marker, because the browser may skip its native Leave prompt.
/// Mark this page, not its last attempted timestamp: an older write may remain after a failed
/// attempt, and an in-flight write may finish after this synchronous notification.
pub fn leaving(files: &Files) {
    // This page may have returned from BFCache after another same-tab page changed the
    // session value. A real departure/reload must identify this page again, not that one.
    let _ = remember_page(&files.keep_page.borrow());
    if !files.suppress_recovery_after_leave.get() || !files.autosave_owned.get() {
        return;
    }
    let Ok(storage) = local() else { return };
    let markers = (0..crate::RECOVERY_LEAVE_SLOTS)
        .map(|slot| storage.get_item(&left_key(slot)).ok().flatten().and_then(|text| crate::LeaveMarker::parse(&text)))
        .collect::<Vec<_>>();
    let owner = files.keep_page.borrow();
    let Some((slot, marker)) = crate::next_leave_marker(&markers, &owner) else { return };
    let text = serde_json::json!({"owner": marker.owner, "order": marker.order}).to_string();
    let key = left_key(slot);
    if storage.set_item(&key, &text).is_ok() && storage.get_item(&key).ok().flatten().as_deref() != Some(text.as_str()) {
        log::info!("recovery Leave intent changed concurrently");
    }
}

fn was_left(owner: &str) -> bool {
    let Ok(storage) = local() else { return false };
    (0..crate::RECOVERY_LEAVE_SLOTS).any(|slot| {
        storage.get_item(&left_key(slot)).ok().flatten().and_then(|text| crate::LeaveMarker::parse(&text)).is_some_and(|m| m.owner == owner)
    })
}

/// A reload changes only the marker belonging to the prior page in this same tab/channel.
fn clear_left_owner(owner: &str) {
    let Ok(storage) = local() else { return };
    for slot in 0..crate::RECOVERY_LEAVE_SLOTS {
        let key = left_key(slot);
        if storage.get_item(&key).ok().flatten().and_then(|text| crate::LeaveMarker::parse(&text)).is_some_and(|m| m.owner == owner) {
            let _ = storage.remove_item(&key);
        }
    }
}

/// Session storage survives a reload, but is separate between tabs. Update the identity before
/// async startup so a tab reloading an unrelated abandoned recovery cannot exempt its owner.
fn remember_page(page: &str) -> Option<String> {
    let storage = web_sys::window()?.session_storage().ok().flatten()?;
    let key = crate::channel::key("solidcraft.recovery.page");
    let previous = storage.get_item(&key).ok().flatten().filter(|owner| crate::valid_recovery_owner(owner));
    storage.set_item(&key, page).ok()?;
    previous
}

/// This page was loaded by reloading the last one (the browser's navigation timing says so).
fn reloaded() -> bool {
    let Some(performance) = web_sys::window().and_then(|w| w.performance()) else { return false };
    let entry = performance.get_entries_by_type("navigation").get(0);
    Reflect::get(&entry, &"type".into()).ok().and_then(|t| t.as_string()).is_some_and(|t| t == "reload")
}

pub enum RecoveredCopy {
    /// A plain design enters the normal staged Open path with progress and Cancel.
    Design(String),
    /// Keep the editor and its base document together when restoring a draft.
    Form(Box<FormOpening>),
}

/// A draft and its base stay isolated until the timeline and editor both restore.
pub struct FormOpening {
    opening: Option<solidcraft_engine::OpenSteps>,
    session: Option<solidcraft_engine::Session>,
    document: solidcraft_engine::doc::Document,
    draft: Vec<u8>,
    original_path: Option<String>,
    staged_path: String,
}
impl FormOpening {
    pub fn progress(&self) -> (usize, usize) {
        self.opening.as_ref().map_or((0, 0), solidcraft_engine::OpenSteps::progress)
    }

    /// Evaluate at most one base feature per page frame, then attach the draft.
    pub fn step(&mut self) -> Result<Option<Box<solidcraft_engine::Session>>, String> {
        let opening = self.opening.as_mut().ok_or("Form recovery opening is missing")?;
        if !opening.done() {
            opening.step();
            return Ok(None);
        }
        let opening = self.opening.take().ok_or("Form recovery opening is missing")?;
        let mut session = self.session.take().ok_or("Form recovery session is missing")?;
        opening.finish(&mut session).map_err(|error| error.to_string())?;
        solidcraft_engine::recovery::attach_draft(&mut session, &self.document, &self.draft).map_err(|error| error.to_string())?;
        session.path.clone_from(&self.original_path);
        Ok(Some(Box::new(session)))
    }
}
impl Drop for FormOpening {
    fn drop(&mut self) {
        let _ = vfs::remove(&self.staged_path);
    }
}

pub fn recovered_kept(id: &str, original_path: Option<&str>) -> Result<RecoveredCopy, String> {
    recovered_copy(kept_path(id), original_path)
}

pub fn recovered_session(original_path: Option<&str>) -> Result<RecoveredCopy, String> {
    recovered_copy(format!("{OPFS}{RECOVERY}"), original_path)
}

fn recovered_copy(path: String, original_path: Option<&str>) -> Result<RecoveredCopy, String> {
    use solidcraft_engine::io;
    let bytes = vfs::read(&path, io::MAX_DESIGN_BYTES).map_err(|e| e.to_string())?;
    if io::has_form_recovery_draft(&bytes).map_err(|e| e.to_string())? {
        let (mut document, draft) = io::read_recovery_container(&bytes).map_err(|error| error.to_string())?;
        solidcraft_engine::resolve_design_links(&mut document, original_path);
        let draft = draft.ok_or("Form recovery draft is missing")?;
        let staged_path = format!("{path}.base.sc");
        vfs::insert(&staged_path, io::write_design_container(&document).map_err(|error| error.to_string())?);
        // Recovery restores the base exactly; ordinary Open may omit legacy
        // print-face metadata according to a preference after opening.
        let mut session = solidcraft_engine::Session::default();
        session.keep_print_faces = true;
        let opening = match solidcraft_engine::OpenSteps::start(&serde_json::json!({"path":staged_path}), session.validation()) {
            Ok(Some(opening)) => opening,
            result => {
                let _ = vfs::remove(&staged_path);
                return Err(match result {
                    Err(error) => error.to_string(),
                    _ => "Form recovery base could not enter staged opening".into(),
                });
            }
        };
        return Ok(RecoveredCopy::Form(Box::new(FormOpening {
            opening: Some(opening),
            session: Some(session),
            document,
            draft,
            original_path: original_path.map(str::to_owned),
            staged_path,
        })));
    }

    // Relative links belong to the original design's folder, including remembered disk designs.
    let mut doc = io::read_design(&bytes).map_err(|e| e.to_string())?;
    solidcraft_engine::resolve_design_links(&mut doc, original_path);
    let bytes = io::write_design_container(&doc).map_err(|e| e.to_string())?;
    vfs::insert(&path, bytes);
    Ok(RecoveredCopy::Design(path))
}

/// Pick files on the computer: the File System Access picker where there is one, else an
/// `<input type=file>`. Read files arrive in `files.incoming`.
pub fn pick_from_disk(files: &Rc<Files>, intent: Intent) {
    let Some(window) = web_sys::window() else { return };
    let picker = Reflect::get(&window, &"showOpenFilePicker".into()).ok().and_then(|f| f.dyn_into::<Function>().ok());
    match picker {
        Some(f) => {
            // A design from the computer's disk keeps its file, so Save writes back to it.
            let on_disk = intent == Intent::Open && disk::supported();
            let opts = if on_disk {
                disk::open_options()
            } else {
                let opts = Object::new();
                let _ = Reflect::set(&opts, &"multiple".into(), &JsValue::FALSE);
                opts
            };
            let promise = f.call1(&window, &opts);
            let files = files.clone();
            spawn_local(async move {
                let r = async {
                    let p: js_sys::Promise = promise.map_err(err)?.dyn_into().map_err(|_| "no promise".to_string())?;
                    let handles: Array = JsFuture::from(p).await.map_err(err)?.dyn_into().map_err(|_| "no files".to_string())?;
                    let _reading = Reading::start(&files);
                    for h in handles.iter() {
                        let h: FileSystemFileHandle = h.dyn_into().map_err(|_| "not a file".to_string())?;
                        let bytes = read_handle(&h).await?;
                        if on_disk && solidcraft_engine::io::is_design_path(&h.name()) {
                            let path = disk::arrive(&h, bytes);
                            files.opened.borrow_mut().push(path);
                            files.wake();
                        } else {
                            files.arrive(h.name(), bytes, intent);
                        }
                    }
                    Ok::<(), String>(())
                };
                match r.await {
                    Ok(()) => {}
                    // Closing the picker is no error.
                    Err(e) if e.contains("abort") || e.contains("Abort") => {}
                    Err(e) => files.say(format!("open: {e}"), true),
                }
            });
        }
        None => input_picker(files, intent),
    }
}

fn input_picker(files: &Rc<Files>, intent: Intent) {
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else { return };
    let Ok(input) = doc.create_element("input").map(|e| e.unchecked_into::<web_sys::HtmlInputElement>()) else { return };
    input.set_type("file");
    // Everything the browser build opens, from the format registry: cadmpeg is pure Rust, so
    // FreeCAD and Rhino files are part of it, and so are the DXF and SVG drawings Open and Insert take.
    let extensions = solidcraft_engine::io::formats::open_extensions(true);
    input.set_accept(&disk::input_accept(&extensions, apple_touch()));
    // Attached (hidden) while it is open: some browsers ignore a click on a detached input.
    let _ = input.set_attribute("style", "display:none");
    if let Some(body) = doc.body() {
        let _ = body.append_child(&input);
    }
    let (files, el) = (files.clone(), input.clone());
    let on_change = Closure::once_into_js(move || {
        el.remove();
        let Some(list) = el.files() else { return };
        for i in 0..list.length() {
            let Some(f) = list.get(i) else { continue };
            let files = files.clone();
            let reading = Reading::start(&files);
            spawn_local(async move {
                let _reading = reading;
                match blob_bytes(&f).await {
                    Ok(b) => files.arrive(f.name(), b, intent),
                    Err(e) => files.say(format!("{}: {e}", f.name()), true),
                }
            });
        }
    });
    input.set_onchange(Some(on_change.unchecked_ref()));
    input.click();
}

/// Ask for one file of these types (`extensions`, e.g. `["dxf"]`) with a plain file input, the
/// dialog every browser has. The answer is the file's path in the engine's files (under
/// [`UPLOAD`], as for a file picked in the disk dialog), so the command that asked runs on it;
/// `None` when the dialog was closed or the file could not be read.
pub fn pick_upload(files: &Rc<Files>, extensions: &[&str]) -> impl std::future::Future<Output = Option<String>> + use<> {
    // Shown now, in the click: a file dialog needs the user's gesture.
    let chosen = choose_file(&disk::input_accept(extensions, apple_touch()));
    let limit = disk::upload_limit(extensions);
    let files = files.clone();
    async move {
        let read = async {
            let value = JsFuture::from(chosen?).await.map_err(err)?;
            // Closing the dialog answers no file: nothing to say.
            let Ok(file) = value.dyn_into::<web_sys::File>() else { return Ok(None) };
            let name = file.name();
            if limit.is_some_and(|max| !file.size().is_finite() || file.size() > max as f64) {
                return Err(format!("{name}: the file is too large"));
            }
            let bytes = blob_bytes(&file).await.map_err(|e| format!("{name}: {e}"))?;
            let path = format!("{UPLOAD}{name}");
            vfs::insert(&path, bytes);
            Ok(Some(path))
        };
        match read.await {
            Ok(path) => path,
            Err(e) => {
                files.say(format!("open: {e}"), true);
                None
            }
        }
    }
}

/// Ask for one or more files of these types. Insert Mesh uses this. The answer is each file's
/// path in the engine's files; none when the dialog was closed or nothing could be read.
pub fn pick_uploads(files: &Rc<Files>, extensions: &[&str]) -> impl std::future::Future<Output = Vec<String>> + use<> {
    let chosen = choose_files(&disk::input_accept(extensions, apple_touch()));
    let limit = disk::upload_limit(extensions);
    let files = files.clone();
    async move {
        let read = async {
            let value = JsFuture::from(chosen?).await.map_err(err)?;
            let Ok(list) = value.dyn_into::<FileList>() else { return Ok(Vec::new()) };
            let mut paths = Vec::new();
            for i in 0..list.length() {
                let Some(file) = list.get(i) else { continue };
                let name = file.name();
                if limit.is_some_and(|max| !file.size().is_finite() || file.size() > max as f64) {
                    return Err(format!("{name}: the file is too large"));
                }
                let bytes = blob_bytes(&file).await.map_err(|e| format!("{name}: {e}"))?;
                let path = format!("{UPLOAD}{name}");
                vfs::insert(&path, bytes);
                paths.push(path);
            }
            Ok(paths)
        };
        match read.await {
            Ok(paths) => paths,
            Err(e) => {
                files.say(format!("open: {e}"), true);
                Vec::new()
            }
        }
    }
}

/// The page runs on an iPhone or iPad, whose file inputs offer every file (`disk::input_accept`).
fn apple_touch() -> bool {
    web_sys::window().is_some_and(|w| {
        let nav = w.navigator();
        disk::apple_touch(&nav.user_agent().unwrap_or_default(), nav.max_touch_points())
    })
}

/// Show a hidden `<input type=file>` offering `accept` (call in the click). The promise answers
/// the picked `File`, or `null` when the dialog is closed (the input's `cancel` event).
fn choose_file(accept: &str) -> Result<js_sys::Promise, String> {
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("this page can't show a file dialog")?;
    let input = doc.create_element("input").map_err(err)?.dyn_into::<web_sys::HtmlInputElement>().map_err(|_| "no file input".to_string())?;
    input.set_type("file");
    input.set_accept(accept);
    // Attached (hidden) while it is open: some browsers ignore a click on a detached input.
    input.set_attribute("style", "display:none").map_err(err)?;
    doc.body().ok_or("this page has no body")?.append_child(&input).map_err(err)?;
    let promise = js_sys::Promise::new(&mut |resolve: Function, _reject: Function| {
        // One answer for a pick or a cancel; read from the event, so it does not keep the input.
        let done = Closure::once_into_js(move |event: web_sys::Event| {
            let file = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()).and_then(|input| {
                input.set_onchange(None);
                input.set_oncancel(None);
                input.remove();
                input.files().and_then(|list| list.get(0))
            });
            let _ = resolve.call1(&JsValue::UNDEFINED, &file.map_or(JsValue::NULL, JsValue::from));
        });
        input.set_onchange(Some(done.unchecked_ref()));
        input.set_oncancel(Some(done.unchecked_ref()));
    });
    input.click();
    Ok(promise)
}

/// Show a hidden `<input type=file multiple>` offering `accept` (call in the click). The promise
/// answers the picked [`FileList`], or `null` when the dialog is closed.
fn choose_files(accept: &str) -> Result<js_sys::Promise, String> {
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("this page can't show a file dialog")?;
    let input = doc.create_element("input").map_err(err)?.dyn_into::<web_sys::HtmlInputElement>().map_err(|_| "no file input".to_string())?;
    input.set_type("file");
    input.set_accept(accept);
    input.set_multiple(true);
    input.set_attribute("style", "display:none").map_err(err)?;
    doc.body().ok_or("this page has no body")?.append_child(&input).map_err(err)?;
    let promise = js_sys::Promise::new(&mut |resolve: Function, _reject: Function| {
        let done = Closure::once_into_js(move |event: web_sys::Event| {
            let list = event.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()).and_then(|input| {
                input.set_onchange(None);
                input.set_oncancel(None);
                input.remove();
                input.files()
            });
            let _ = resolve.call1(&JsValue::UNDEFINED, &list.map_or(JsValue::NULL, JsValue::from));
        });
        input.set_onchange(Some(done.unchecked_ref()));
        input.set_oncancel(Some(done.unchecked_ref()));
    });
    input.click();
    Ok(promise)
}

/// Read files dropped on the page.
/// `theme`: the pointer is over Preferences' Import tile, so the files are themes.
pub fn take_drops(files: &Rc<Files>, raw: &mut egui::RawInput, theme: bool) {
    let intent = if theme { Intent::Theme } else { Intent::Insert };
    for f in std::mem::take(&mut raw.dropped_files) {
        let files = files.clone();
        let reading = Reading::start(&files);
        spawn_local(async move {
            let _reading = reading;
            let name = f.path().file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "dropped".into());
            match f.bytes_async().await {
                Ok(b) => files.arrive(name, b, intent),
                Err(e) => files.say(format!("{name}: {e}"), true),
            }
        });
    }
}

/// Hold this page's browser lock while it runs, so other tabs know its kept copies are in use
/// (`keep.rs`). Browsers without the Web Locks API hold none; their copies are then offered by
/// any later page.
fn hold_page_lock(page: &str) {
    let Some(locks) = web_locks() else { return };
    let Ok(request) = Reflect::get(&locks, &"request".into()).and_then(|f| f.dyn_into::<Function>()) else { return };
    // A promise that never settles: the lock is let go only when the page goes.
    let hold = Closure::<dyn FnMut(JsValue) -> js_sys::Promise>::new(|_lock: JsValue| js_sys::Promise::new(&mut |_, _| {}));
    let name = format!("{}{page}", keep::LOCK_PREFIX);
    if let Err(e) = request.call2(&locks, &name.into(), hold.as_ref().unchecked_ref()) {
        log::info!("keep: no page lock: {}", err(e));
    }
    // The callback lives as long as the page.
    hold.forget();
}

fn web_locks() -> Option<JsValue> {
    let nav = web_sys::window()?.navigator();
    Reflect::get(&nav, &"locks".into()).ok().filter(|l| l.is_object())
}

/// The pages still open (in this browser profile) that hold their lock.
async fn live_pages() -> Vec<String> {
    let query = async {
        let locks = web_locks().ok_or("no Web Locks")?;
        let f: Function = Reflect::get(&locks, &"query".into()).map_err(err)?.dyn_into().map_err(|_| "no query".to_string())?;
        let p: js_sys::Promise = f.call0(&locks).map_err(err)?.dyn_into().map_err(|_| "no promise".to_string())?;
        let state = JsFuture::from(p).await.map_err(err)?;
        let held: Array = Reflect::get(&state, &"held".into()).map_err(err)?.dyn_into().map_err(|_| "no list".to_string())?;
        Ok::<_, String>(
            held.iter()
                .take(10_000)
                .filter_map(|l| Reflect::get(&l, &"name".into()).ok()?.as_string())
                .filter_map(|n| n.strip_prefix(keep::LOCK_PREFIX).map(str::to_string))
                .collect(),
        )
    };
    query.await.unwrap_or_else(|e| {
        log::info!("keep: open pages unknown ({e})");
        Vec::new()
    })
}

/// The kept copies among the stored files: (copy, when its design's file was last written), and
/// the ids of designs stored without their metadata.
struct Found {
    copies: Vec<(keep::Entry, Option<f64>)>,
    orphans: Vec<String>,
}

fn kept_copies(all: &[(String, Vec<u8>, f64)]) -> Found {
    let modified = |path: &str| path.strip_prefix(OPFS).and_then(|n| all.iter().find(|(name, _, _)| name == n)).map(|(_, _, m)| *m);
    let mut copies = Vec::new();
    let mut designs = Vec::new();
    for (name, bytes, _) in all {
        match keep::parse_name(name) {
            Some((id, keep::Part::Meta)) => {
                if let Some(e) = keep::Entry::parse(id, bytes) {
                    let saved = e.path.as_deref().and_then(modified);
                    copies.push((e, saved));
                }
            }
            Some((id, keep::Part::Design)) => designs.push(id.to_string()),
            None => {}
        }
    }
    // A copy is whole only with its design.
    copies.retain(|(e, _)| designs.contains(&e.id));
    let orphans = designs.into_iter().filter(|id| !copies.iter().any(|(e, _)| &e.id == id)).collect();
    Found { copies, orphans }
}

/// Offer the copies earlier pages left that hold unsaved work, and remove those their design's
/// later save made stale (and parts without the rest), leaving open pages' copies alone.
fn sort_kept(files: &Rc<Files>, found: Found, live: &[String]) {
    let mut offered = Vec::new();
    let mut gone = Vec::new();
    for (e, saved) in found.copies {
        match keep::fate(&e, live, saved) {
            keep::Fate::Offer => offered.push(e),
            keep::Fate::Drop => gone.push(e.id),
            keep::Fate::Leave => {}
        }
    }
    gone.extend(found.orphans.into_iter().filter(|id| !keep::page_of(id).is_some_and(|p| live.iter().any(|l| l == p))));
    keep::order_offered(&mut offered);
    *files.keep_offered.borrow_mut() = offered;
    for id in gone {
        remove_kept(files, &id);
    }
}

/// The path (in the engine's files) a kept copy opens from.
pub fn kept_path(id: &str) -> String {
    format!("{OPFS}{}", keep::design_file(id))
}

/// Write the copy of a design with unsaved changes (`bytes`, described by `entry`) that holds
/// its revision `revision`. Its metadata goes last, so a copy is never offered half written.
pub fn write_kept(files: &Rc<Files>, entry: &keep::Entry, bytes: Rc<Vec<u8>>, revision: KeptRevision) {
    let id = entry.id.clone();
    if !files.keeping.borrow_mut().insert(id.clone()) {
        return;
    }
    files.kept.borrow_mut().entry(id.clone()).or_insert(None);
    let meta = entry.to_json();
    let files = files.clone();
    spawn_local(async move {
        let r = async {
            write_file(&keep::design_file(&id), &bytes).await?;
            write_file(&keep::meta_file(&id), meta.as_bytes()).await
        };
        match r.await {
            Ok(()) => {
                files.kept.borrow_mut().insert(id.clone(), Some(revision));
                files.kept_failed.borrow_mut().remove(&id);
            }
            Err(e) => {
                files.kept_failed.borrow_mut().insert(id.clone(), js_sys::Date::now());
                files.say(format!("keeping unsaved work in this browser: {e}"), true)
            }
        }
        files.keeping.borrow_mut().remove(&id);
        files.wake();
    });
}

/// Remove kept copy `id` (its design was saved, closed, discarded or restored).
pub fn remove_kept(files: &Rc<Files>, id: &str) {
    let id = id.to_string();
    if !files.keeping.borrow_mut().insert(id.clone()) {
        return;
    }
    let _ = vfs::remove(&kept_path(&id));
    files.last_copy.take();
    files.kept_failed.borrow_mut().remove(&id);
    let files = files.clone();
    spawn_local(async move {
        // The metadata first: what's left without it is never offered.
        let _ = remove_file(&keep::meta_file(&id)).await;
        let _ = remove_file(&keep::design_file(&id)).await;
        files.kept.borrow_mut().remove(&id);
        files.keeping.borrow_mut().remove(&id);
        files.wake();
    });
}
