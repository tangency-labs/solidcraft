//! Designs on the computer's own disk, through the File System Access API (Chrome, Edge, Opera):
//! Save As and Open show the browser's file dialogs, and the chosen file's handle is kept (in
//! memory, and in IndexedDB so Save still reaches the file after a reload) so Save writes back to
//! it. To the engine such a design is the file `/disk/<id>/<name>`: it saves there like anywhere,
//! and [`flush`](crate::files::flush) forwards what it wrote to the handle. Browsers without the
//! API (Firefox, Safari) keep designs in the origin private file system (`files.rs`).
//!
//! The path logic is plain Rust and tested natively; the browser calls are wasm-only.
#![cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]

/// Where a design on the computer's disk appears to the engine.
pub const PREFIX: &str = "/disk/";

/// Where designs kept in the browser's private storage (OPFS) appear to the engine.
pub const OPFS_PREFIX: &str = "/opfs/";
/// Paths written here are handed to the user as downloads.
pub const DOWNLOADS_PREFIX: &str = "/downloads/";
pub const UPLOAD_PREFIX: &str = "/upload/";

/// The autosave of unsaved work (in OPFS: `recovery.sc` and `recovery.json`), named with
/// `solidcraft_engine::io::DESIGN_EXT`.
pub const RECOVERY: &str = "recovery.sc";
/// The autosaves earlier releases kept, newest first, one per entry of
/// `solidcraft_engine::io::LEGACY_DESIGN_EXTS` (compatibility shim, docs/compatibility.md): the
/// newest is recovered when there is no current one.
pub const LEGACY_RECOVERY: [&str; 1] = ["recovery.solidcraft"];
pub const RECOVERY_META: &str = "recovery.json";

/// Where what a command wrote to an engine path goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteTo {
    /// The browser's private storage: the design (or recovery file) keeps its name there.
    Opfs,
    /// A file on the computer, through its handle.
    Disk,
    /// A download.
    Download,
    /// Kept only in memory (uploads).
    Memory,
}

/// Route a write by its path. OPFS paths always go to OPFS, whatever the browser can do: a design
/// opened from the browser's storage keeps saving there until the user picks Save As.
pub fn route(path: &str) -> WriteTo {
    if path.starts_with(OPFS_PREFIX) {
        WriteTo::Opfs
    } else if parse(path).is_some() {
        WriteTo::Disk
    } else if path.starts_with(DOWNLOADS_PREFIX) {
        WriteTo::Download
    } else {
        WriteTo::Memory
    }
}

/// A design save needs a persistent destination. Disk handles are resolved by
/// the asynchronous writer, including handles recalled from IndexedDB.
pub fn design_save_route(path: &str) -> Result<WriteTo, &'static str> {
    let target = route(path);
    let valid = match target {
        WriteTo::Opfs => path.strip_prefix(OPFS_PREFIX).is_some_and(|name| !name.is_empty() && !name.contains('/') && !own_file(name)),
        WriteTo::Disk | WriteTo::Download => true,
        WriteTo::Memory => false,
    };
    if valid { Ok(route(path)) } else { Err("this browser cannot keep a design at that path; use Save As to choose a file") }
}

/// The engine path of the design `name` kept under handle `id`.
pub fn path(id: &str, name: &str) -> String {
    format!("{PREFIX}{id}/{name}")
}

/// The handle id and file name of an engine path made by [`path`].
pub fn parse(path: &str) -> Option<(&str, &str)> {
    let (id, name) = path.strip_prefix(PREFIX)?.split_once('/')?;
    (!id.is_empty() && !name.is_empty() && !name.contains('/')).then_some((id, name))
}

/// The pairs of recent designs on the computer that may be one file: the browser hands out a new
/// handle (and so a new id) each time a file is picked, so only the handles can tell. Two
/// entries can only be one file when they have the same name; the earlier entry comes first.
pub fn same_name_pairs(recent: &[String]) -> Vec<(String, String)> {
    let disk: Vec<(&str, &str)> = recent.iter().filter_map(|p| parse(p)).collect();
    let mut pairs = Vec::new();
    for (i, (first, name)) in disk.iter().enumerate() {
        for (second, other) in &disk[i + 1..] {
            if name == other && first != second {
                pairs.push((first.to_string(), second.to_string()));
            }
        }
    }
    pairs
}

/// The recent designs to drop because an earlier (newer) entry names the same file on the
/// computer (#23033), each with the entry that stays: (kept, repeat). `same` says whether two
/// handle ids (as [`same_name_pairs`] gives them) are one file.
pub fn same_file_repeats(recent: &[String], same: impl Fn(&str, &str) -> bool) -> Vec<(String, String)> {
    let mut kept: Vec<(&str, &String)> = Vec::new();
    let mut repeats = Vec::new();
    for p in recent {
        let Some((id, _)) = parse(p) else { continue };
        if kept.iter().any(|(k, _)| *k == id) {
            // The same path twice: the list itself never keeps a path twice.
            continue;
        }
        match kept.iter().find(|(k, _)| same(k, id)) {
            Some((_, first)) => repeats.push(((*first).clone(), p.clone())),
            None => kept.push((id, p)),
        }
    }
    repeats
}

/// A handle id from the time and a random number.
pub fn make_id(ms: u64, random: u64) -> String {
    format!("{ms:x}-{random:x}")
}

/// How long a remembered file may go unused, and unreferenced by the recent designs and the
/// autosave, before the browser's copy of its handle is dropped.
pub const HANDLE_MAX_AGE_MS: f64 = 90.0 * 24.0 * 3600.0 * 1000.0;

/// What to do with the remembered handles.
#[derive(Debug, Default, PartialEq)]
pub struct PrunePlan {
    /// Handles to forget.
    pub delete: Vec<String>,
    /// Handles seen unused for the first time: start their clock.
    pub stamp: Vec<String>,
}

/// Decide which of the remembered handles `ids` (id, when it was last stamped) to forget: those
/// that no recent design or autosave (`keep`) names and that have gone unused for `max_age`. One
/// never stamped starts its clock now, so a file another tab has just saved is never dropped.
pub fn plan_prune(ids: &[(String, Option<f64>)], keep: &std::collections::HashSet<String>, now: f64, max_age: f64) -> PrunePlan {
    let mut plan = PrunePlan::default();
    for (id, stamped) in ids.iter().filter(|(id, _)| !keep.contains(id)) {
        match stamped {
            None => plan.stamp.push(id.clone()),
            Some(at) if now - at > max_age => plan.delete.push(id.clone()),
            Some(_) => {}
        }
    }
    plan
}

/// Where a design saved with Save As goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveTarget {
    /// A file the user picks on their computer.
    Disk,
    /// The browser's private storage (OPFS): what browsers without the API have always done.
    Browser,
    /// Not a design (an export): handed over as a download.
    Download,
}

/// Choose where a Save As goes: designs to the disk when the browser can pick a file, else into
/// the browser's storage; anything else is a download.
pub fn save_target(api: bool, design: bool) -> SaveTarget {
    match (design, api) {
        (false, _) => SaveTarget::Download,
        (true, true) => SaveTarget::Disk,
        (true, false) => SaveTarget::Browser,
    }
}

/// What a design's download says and offers. On a touch device the page can't know whether the file
/// arrived: a browser inside another app may drop it without an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadChoice {
    /// A computer: the download, as ever.
    Plain,
    /// The browser can share this very file.
    Share,
    /// It can't: a copy stays in the browser's own files, if it could be `kept`.
    Browser { kept: bool },
}

pub fn download_choice(coarse: bool, can_share: bool, kept: bool) -> DownloadChoice {
    match (coarse, can_share) {
        (false, _) => DownloadChoice::Plain,
        (true, true) => DownloadChoice::Share,
        (true, false) => DownloadChoice::Browser { kept },
    }
}

impl DownloadChoice {
    pub fn text(self, name: &str, error: &str) -> String {
        use solidcraft_ui_egui::tr;
        match self {
            Self::Plain => format!("Downloaded {name}"),
            Self::Share => tr!("web.download.share_text", name = name),
            Self::Browser { kept: true } => tr!("web.download.browser_kept", name = name),
            Self::Browser { kept: false } => tr!("web.download.browser_unkept", name = name, error = error),
        }
    }
}

pub fn share_cancelled(error_name: &str) -> bool {
    error_name == "AbortError"
}

/// Does a picker for `extensions` (what the command reads; `&[]`: anything) belong to a design?
/// Only those go through the disk dialog; inserting a STEP or mesh keeps using the file window.
pub fn opens_design(extensions: &[&str]) -> bool {
    extensions.is_empty() || extensions.iter().any(|e| solidcraft_engine::io::DESIGN_EXTS.contains(e))
}

/// Where an Open for `extensions` (what the command reads; `&[]`: anything) is answered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpenRoute {
    /// The browser's open dialog for a design: the file keeps its handle, so Save writes back.
    Disk,
    /// The "Files in this browser" window, where the browser can't open a design from the disk.
    Panel,
    /// A plain file input that offers these types: the file is read into the engine's files and
    /// the command runs on it (Insert DXF or SVG, images, meshes, imported settings).
    Upload,
}

/// Choose how an Open for `extensions` asks for its file; `api`: the browser can open a file
/// from the disk and keep its handle.
pub fn open_route(api: bool, extensions: &[&str]) -> OpenRoute {
    match (opens_design(extensions), api) {
        (true, true) => OpenRoute::Disk,
        (true, false) => OpenRoute::Panel,
        (false, _) => OpenRoute::Upload,
    }
}

/// Whether `ext` ends in a Creo file's version (`.prt.12`). The dialogs list these last: they show
/// the start of the list, where the 99 versions of each type would hide the named formats (#45600).
fn is_version(ext: &str) -> bool {
    ext.rsplit('.').next().is_some_and(|last| last.parse::<u8>().is_ok())
}

/// The `accept` list of a file input for `extensions` (with or without their dot): ".dxf,.svg".
/// It takes no wildcards, so a Creo file's versions are listed (`.prt.1`), after everything else.
pub fn accept_list(extensions: &[&str]) -> String {
    let mut list: Vec<String> = extensions
        .iter()
        .map(|e| e.trim().trim_start_matches('.'))
        .filter(|e| !e.is_empty())
        .flat_map(|e| solidcraft_engine::io::dialog_extensions(&e.to_ascii_lowercase()))
        .map(|e| format!(".{e}"))
        .collect();
    list.sort_by_key(|e| is_version(e));
    list.join(",")
}

/// The `accept` of a file input for `extensions` on this device (`apple_touch`: an iPhone or
/// iPad). The picker there offers only files of a type the system knows from the list and greys
/// out the rest, `.solidcraft` designs among them, since no system type has that extension
/// (#6977). So it offers every file there, and the opener checks what it gets.
pub fn input_accept(extensions: &[&str], apple_touch: bool) -> String {
    if apple_touch { String::new() } else { accept_list(extensions) }
}

/// The extensions the disk picker offers (`showOpenFilePicker`), dotted: everything the browser
/// build opens, from the format registry, designs first (its first row), Creo versions last. The picker
/// refuses its whole call for one extension outside the File System Access rule ("validate a
/// suffix": a leading dot, no dot at the end, at most 16 long, only ASCII letters, digits, `+` and
/// `.`), so such an extension (`.kicad_pcb`) is left out; the picker's "All files" still reaches it.
pub fn picker_extensions() -> Vec<String> {
    let suffix_ok =
        |s: &str| s.starts_with('.') && !s.ends_with('.') && s.len() <= 16 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'.');
    let mut list: Vec<String> = solidcraft_engine::io::formats::open_extensions(true)
        .into_iter()
        .flat_map(solidcraft_engine::io::dialog_extensions)
        .map(|e| format!(".{e}"))
        .filter(|e| suffix_ok(e))
        .collect();
    list.sort_by_key(|e| is_version(e));
    list
}

/// The browser runs on an iPhone or iPad (every browser there is WebKit), from its
/// `navigator.userAgent` and `navigator.maxTouchPoints`. iPadOS presents itself as a Mac; only its
/// touch screen tells them apart.
pub fn apple_touch(user_agent: &str, touch_points: i32) -> bool {
    ["iPhone", "iPad", "iPod"].iter().any(|d| user_agent.contains(d)) || (user_agent.contains("Macintosh") && touch_points > 1)
}

/// How much of what only passes through the page (see [`passes_through`]) stays in its memory.
pub const PASSING_BYTES: u64 = 64 * 1024 * 1024;

/// Whether the engine's file at `path` was only on its way: an export already handed to the
/// browser as a download, or a mesh or STEP file (and a glTF file's buffers) that an import has
/// read into the design. Images, environments, point clouds and designs (one saved as a download
/// too) are read again by the commands that name them, so they are not counted.
pub fn passes_through(path: &str) -> bool {
    (path.starts_with(DOWNLOADS_PREFIX) && !solidcraft_engine::io::is_design_path(path))
        || (path.starts_with(UPLOAD_PREFIX)
            && (solidcraft_engine::io::is_step_path(path)
                || solidcraft_engine::io::is_mesh_path(path)
                || std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("bin"))))
}

/// Which files that only pass through to let go of, oldest first, so that those left hold at most
/// `limit` bytes. The newest stays whatever its size. `held` is (when it was last written, path,
/// bytes) for each file the page holds, in any order.
pub fn passing_to_drop(mut held: Vec<(u64, String, u64)>, limit: u64) -> Vec<String> {
    held.sort_unstable();
    let mut total = held.iter().map(|(_, _, bytes)| *bytes).fold(0, u64::saturating_add);
    held.pop();
    let mut dropped = Vec::new();
    for (_, path, bytes) in held {
        if total <= limit {
            break;
        }
        total = total.saturating_sub(bytes);
        dropped.push(path);
    }
    dropped
}

/// The largest file an upload for `extensions` reads: images go into a canvas, which has a size
/// limit, so a bigger one is refused before it is read. `None`: the importer checks the file.
pub fn upload_limit(extensions: &[&str]) -> Option<usize> {
    let image = |e: &&str| ["png", "jpg", "jpeg"].contains(&e.trim_start_matches('.').to_ascii_lowercase().as_str());
    (!extensions.is_empty() && extensions.iter().all(image)).then_some(solidcraft_engine::doc::canvas::MAX_CANVAS_BYTES)
}

/// The file type a Save As dialog offers for `name`: (description, MIME type, extension). A
/// design is `.sc` unless the name already has another design extension, which it keeps: a
/// linked design file (`.scprt`, `.scasm`) is described by what it holds, as the desktop
/// packages describe it.
pub fn save_type(name: &str) -> (&'static str, &'static str, String) {
    let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("json") => ("Plain JSON design", "application/json", ".json".into()),
        Some("scprt") => ("SolidCraft Part", "application/octet-stream", ".scprt".into()),
        Some("scasm") => ("SolidCraft Assembly", "application/octet-stream", ".scasm".into()),
        Some("scdwg") => ("SolidCraft Drawing", "application/octet-stream", ".scdwg".into()),
        Some(e) if solidcraft_engine::io::is_design_ext(e) => ("SolidCraft design", "application/octet-stream", format!(".{e}")),
        _ => ("SolidCraft design", "application/octet-stream", format!(".{}", solidcraft_engine::io::DESIGN_EXT)),
    }
}

/// Is this a cancelled dialog (the browser's `AbortError`)? Not an error to show.
pub fn is_abort(error_name: &str) -> bool {
    error_name == "AbortError"
}

/// How a browser's file-dialog error reads for saving: the user closed the dialog, the browser
/// refused to show it here (no fresh user gesture, a managed policy, an embedded view), or another
/// failure. Only a refusal falls back to a download; other failures stay errors to show (#28017).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerError {
    Cancelled,
    Refused,
    Failed,
}

/// What a file-dialog error with this `name` means for saving.
pub fn picker_error(error_name: &str) -> PickerError {
    if is_abort(error_name) {
        PickerError::Cancelled
    } else if matches!(error_name, "NotAllowedError" | "SecurityError") {
        PickerError::Refused
    } else {
        PickerError::Failed
    }
}

/// Where a design is saved when the browser refuses its save dialog: a download of `name`, through
/// the same route as Download design. The user gets a file on their computer, never nothing (#28017).
pub fn refused_save_path(name: &str) -> String {
    format!("{DOWNLOADS_PREFIX}{name}")
}

/// Why a design stored in the browser can't take the name `name` (trimmed), if it can't: a name
/// with a slash, `.` or `..` (which the browser's storage refuses), or one SolidCraft keeps for its
/// own files: `reserved` (the recovered design) and the kept copies.
pub fn stored_name_refusal(name: &str, reserved: &[&str]) -> Option<String> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.len() > 200 {
        return Some("give a file name without slashes".into());
    }
    if name == "." || name == ".." {
        return Some(format!("`{name}` is not a file name"));
    }
    if reserved.contains(&name) || crate::keep::parse_name(name).is_some() {
        return Some(own_name(name));
    }
    None
}

fn own_name(name: &str) -> String {
    format!("`{name}` is a name SolidCraft keeps for its own files")
}

/// Why a command may not write `path`, if so: it is the recovered design or a kept copy in the
/// browser's storage, and writing it would lose unsaved work (#35267).
pub fn own_file_refusal(path: &str) -> Option<String> {
    let name = path.strip_prefix(OPFS_PREFIX)?;
    own_file(name).then(|| own_name(name))
}

/// The stored name of a design saved or brought in as `name`, one the browser's storage takes
/// and SolidCraft doesn't use for its own files. A design's name may hold slashes, and may be
/// the autosave's.
pub fn stored_name(name: &str) -> String {
    let name = name.replace(['/', '\\'], "-");
    if !own_file(&name) {
        return name;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    format!("{stem} design.{ext}")
}

/// The stored path for `name` that no stored file has (`taken`): `name`, else `name (2)`,
/// `name (3)`…
pub fn free_path(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let (stem, ext) = name.rsplit_once('.').map_or((name, String::new()), |(stem, ext)| (stem, format!(".{ext}")));
    let first = format!("{OPFS_PREFIX}{name}");
    if !taken(&first) {
        return first;
    }
    // The stored files are finite, so one of these is free.
    (2_u64..).map(|i| format!("{OPFS_PREFIX}{stem} ({i}){ext}")).find(|path| !taken(path)).unwrap_or(first)
}

/// Where Save As puts the design `name` in the browser's storage, where no dialog asks before a
/// file is replaced: under its own name ([`stored_name`]) when no file has it (`taken`) or the
/// file is one of the design's `own`, else under the first free numbered name.
pub fn save_as_path(name: &str, own: &[String], taken: impl Fn(&str) -> bool) -> String {
    let name = stored_name(name);
    let path = format!("{OPFS_PREFIX}{name}");
    if own.contains(&path) { path } else { free_path(&name, taken) }
}

/// The most names looked up in the browser's storage for one save.
const MAX_LOOKUPS: usize = 10_000;

/// [`save_as_path`], passing over names the browser's storage itself holds too: another tab may
/// have stored a file since this one listed its files. `stored` looks a path up in the storage.
pub async fn unused_save_path<F: std::future::Future<Output = Result<bool, String>>>(
    name: &str,
    own: &[String],
    taken: impl Fn(&str) -> bool,
    mut stored: impl FnMut(String) -> F,
) -> Result<String, String> {
    let mut found: Vec<String> = Vec::new();
    while found.len() < MAX_LOOKUPS {
        let path = save_as_path(name, own, |path| taken(path) || found.iter().any(|f| f == path));
        // `taken` again: this tab may have queued a write to the path during the lookup.
        if own.contains(&path) || (!stored(path.clone()).await? && !taken(&path)) {
            return Ok(path);
        }
        found.push(path);
    }
    Err(format!("{name}: no free name in the browser's storage"))
}

/// Is `name` a file SolidCraft keeps in the browser's storage for itself?
fn own_file(name: &str) -> bool {
    [RECOVERY, RECOVERY_META].into_iter().chain(LEGACY_RECOVERY).any(|own| own == name) || crate::keep::parse_name(name).is_some()
}

/// Does a stored-design rename still being stored (`pending`, as old and new names) involve `name`?
fn renaming(pending: &[(String, String)], name: &str) -> bool {
    pending.iter().any(|(from, to)| from == name || to == name)
}

/// Why renaming `from` to `to` must wait, if it must: a rename still being stored has one of
/// them as its old or new name. Two renames to one new name would store both under it and
/// remove both originals.
pub fn rename_waits(pending: &[(String, String)], from: &str, to: &str) -> Option<String> {
    if renaming(pending, to) {
        return Some(format!("{to} is being renamed: try again in a moment"));
    }
    renaming(pending, from).then(|| format!("{from} is being renamed: try again in a moment"))
}

/// Why a save to the stored design `name` must wait, if it must: a rename still being stored has
/// it as its old or new name. The save would bring back the old file after the rename removes
/// it, or overwrite the copy.
pub fn save_waits(pending: &[(String, String)], name: &str) -> Option<String> {
    renaming(pending, name).then(|| format!("{name} is being renamed: save again in a moment"))
}

/// Why the stored file `from` can't be renamed to `to`, if the new extension would change what
/// it is read as: a design keeps a design's extension and a drawing a drawing's, as the desktop
/// library's rename requires. Other files take any name.
pub fn rename_kind_refusal(from: &str, to: &str) -> Option<String> {
    use solidcraft_engine::io;
    if io::is_design_path(from) && !io::is_design_path(to) {
        let extensions = io::DESIGN_EXTS.iter().copied().chain(["json"]).map(|ext| format!(".{ext}")).collect::<Vec<_>>().join(", ");
        return Some(format!("keep a design's extension ({extensions})"));
    }
    (io::is_drawing_path(from) && !io::is_drawing_path(to)).then(|| format!("keep a drawing's extension (.{})", io::DRAWING_EXT))
}

#[cfg(target_arch = "wasm32")]
pub use web::*;

#[cfg(target_arch = "wasm32")]
mod web {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use js_sys::{Array, Function, Object, Promise, Reflect};
    use solidcraft_engine::io::vfs;
    use wasm_bindgen::{JsCast as _, JsValue, closure::Closure};
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    use web_sys::{FileSystemFileHandle, FileSystemHandle, IdbDatabase, IdbObjectStore, IdbOpenDbRequest, IdbRequest, IdbTransactionMode};

    use super::{
        HANDLE_MAX_AGE_MS, PickerError, make_id, parse, path, picker_error, picker_extensions, plan_prune, refused_save_path, same_file_repeats,
        same_name_pairs, save_type,
    };
    use crate::files::{Files, err, read_handle};

    const DB: &str = "solidcraft-disk-handles";
    const STORE: &str = "handles";

    thread_local! {
        /// Handles picked or looked up in this session, by id.
        static HANDLES: RefCell<HashMap<String, FileSystemFileHandle>> = RefCell::new(HashMap::new());
    }

    /// Why a dialog gave no file.
    enum Pick {
        Cancelled,
        /// The browser refused to show the dialog here (no fresh user gesture, a managed policy, an
        /// embedded view). Saving falls back to a download; opening still reports the error.
        Refused(String),
        Failed(String),
    }

    fn failed(e: JsValue) -> Pick {
        let name = Reflect::get(&e, &"name".into()).ok().and_then(|n| n.as_string()).unwrap_or_default();
        let message = err(e);
        match picker_error(&name) {
            PickerError::Cancelled => Pick::Cancelled,
            PickerError::Refused => Pick::Refused(message),
            PickerError::Failed => Pick::Failed(message),
        }
    }

    /// Can this page show the browser's file dialogs and write to the files they pick?
    pub fn supported() -> bool {
        let Some(window) = web_sys::window() else { return false };
        let has = |name: &str| Reflect::get(&window, &name.into()).is_ok_and(|f| f.is_function());
        window.is_secure_context() && has("showSaveFilePicker") && has("showOpenFilePicker")
    }

    fn types(description: &str, mime: &str, extension: &str) -> Array {
        let accept = Object::new();
        let _ = Reflect::set(&accept, &mime.into(), &Array::of1(&extension.into()));
        let entry = Object::new();
        let _ = Reflect::set(&entry, &"description".into(), &description.into());
        let _ = Reflect::set(&entry, &"accept".into(), &accept);
        Array::of1(&entry)
    }

    /// Start a dialog. This must run in the click that asked for it (the browser wants a user
    /// gesture), so it is called before anything is awaited.
    fn start_picker(function: &str, options: &Object) -> Result<Promise, Pick> {
        let window = web_sys::window().ok_or_else(|| Pick::Failed("no window".into()))?;
        let f: Function = Reflect::get(&window, &function.into())
            .map_err(failed)?
            .dyn_into()
            .map_err(|_| Pick::Failed("this browser can't open file dialogs".into()))?;
        f.call1(&window, options).map_err(failed)?.dyn_into().map_err(|_| Pick::Failed("no answer from the file dialog".into()))
    }

    /// Remember a picked file: in memory now, in IndexedDB for the next session.
    fn register(handle: &FileSystemFileHandle) -> String {
        let id = make_id(js_sys::Date::now() as u64, (js_sys::Math::random() * 1e15) as u64);
        HANDLES.with(|h| h.borrow_mut().insert(id.clone(), handle.clone()));
        let (key, kept, name) = (id.clone(), handle.clone(), handle.name());
        spawn_local(async move {
            if let Err(e) = remember(&key, &kept).await {
                log::warn!("the file's handle isn't kept for the next session: {e}");
            }
        });
        path(&id, &name)
    }

    fn save_options(name: &str) -> Object {
        let options = Object::new();
        let _ = Reflect::set(&options, &"suggestedName".into(), &name.into());
        let (description, mime, extension) = save_type(name);
        let _ = Reflect::set(&options, &"types".into(), &types(description, mime, &extension));
        options
    }

    /// "Save to computer…" for a design kept in the browser: write a copy of `bytes` to a file the
    /// user picks (call in the click), or download it where the browser can't pick one or refuses
    /// to. The design itself stays where it is.
    pub fn save_copy(files: &Rc<Files>, name: &str, bytes: Vec<u8>) {
        if !supported() {
            if let Err(e) = crate::files::download(name, &bytes) {
                files.say(format!("{name}: {e}"), true);
            }
            return;
        }
        let name = name.to_string();
        let promise = start_picker("showSaveFilePicker", &save_options(&name));
        let files = files.clone();
        spawn_local(async move {
            let r = async {
                let h: FileSystemFileHandle =
                    JsFuture::from(promise?).await.map_err(failed)?.dyn_into().map_err(|_| Pick::Failed("not a file".into()))?;
                write_handle(&h, &bytes).await.map_err(Pick::Failed)?;
                Ok::<String, Pick>(h.name())
            };
            match r.await {
                Ok(saved) => files.say(format!("Saved a copy to {saved}"), false),
                Err(Pick::Cancelled) => {}
                Err(Pick::Refused(e)) => {
                    // The browser won't show its save dialog here: hand over the copy as a download.
                    log::warn!("the browser refused its save dialog: {e}; saving {name} as a download instead");
                    match crate::files::download(&name, &bytes) {
                        Ok(()) => files.say(format!("Saved a copy as a download: {name}"), false),
                        Err(error) => files.say(format!("save to computer: {e}; saving a download failed: {error}"), true),
                    }
                }
                Err(Pick::Failed(e)) => files.say(format!("save to computer: {e}"), true),
            }
        });
    }

    /// Save As, step one: show the browser's save dialog (call in the click). The answer is the
    /// engine path the design is saved to, `None` when the dialog was closed. If the browser
    /// refuses to show it here, the answer is a download path instead (#28017).
    pub fn pick_save(files: &Rc<Files>, name: &str) -> impl std::future::Future<Output = Option<String>> + use<> {
        let fallback = refused_save_path(name);
        let name = name.to_string();
        let promise = start_picker("showSaveFilePicker", &save_options(&name));
        let files = files.clone();
        async move {
            let handle = match promise {
                Ok(p) => JsFuture::from(p)
                    .await
                    .map_err(failed)
                    .and_then(|h| h.dyn_into::<FileSystemFileHandle>().map_err(|_| Pick::Failed("not a file".into()))),
                Err(e) => Err(e),
            };
            match handle {
                Ok(h) => Some(register(&h)),
                Err(Pick::Cancelled) => None,
                Err(Pick::Refused(e)) => {
                    // The browser won't show its save dialog here: write the design as a download, so
                    // the save is kept. The existing Save As flow marks it saved once that write ends.
                    log::warn!("the browser refused its save dialog: {e}; saving {name} as a download instead");
                    files.say(format!("The browser did not allow its save dialog here; saving {name} as a download instead."), false);
                    Some(fallback)
                }
                Err(Pick::Failed(e)) => {
                    files.say(format!("save: {e}"), true);
                    None
                }
            }
        }
    }

    /// Open, step one: show the browser's open dialog for a design (call in the click). The
    /// answer is the engine path of the file, read into the engine's files; a design keeps its
    /// handle, so Save writes back to the file. `None`: closed, or it could not be read.
    pub fn pick_open(files: &Rc<Files>) -> impl std::future::Future<Output = Option<String>> + use<> {
        let promise = start_picker("showOpenFilePicker", &open_options());
        let files = files.clone();
        async move {
            let r = async {
                let p = promise?;
                let handles: Array = JsFuture::from(p).await.map_err(failed)?.dyn_into().map_err(|_| Pick::Failed("no file".into()))?;
                let h: FileSystemFileHandle = handles.get(0).dyn_into().map_err(|_| Pick::Cancelled)?;
                let bytes = read_handle(&h).await.map_err(Pick::Failed)?;
                Ok((h, bytes))
            };
            match r.await {
                Ok((h, bytes)) => Some(arrive(&h, bytes)),
                Err(Pick::Cancelled) => None,
                Err(Pick::Refused(e)) => {
                    // Opening has no download fallback: a refused Open dialog is still an error.
                    files.say(format!("open: {e}"), true);
                    None
                }
                Err(Pick::Failed(e)) => {
                    files.say(format!("open: {e}"), true);
                    None
                }
            }
        }
    }

    /// The options of the open dialog: a single file, designs and CAD files listed first.
    pub fn open_options() -> Object {
        let options = Object::new();
        let _ = Reflect::set(&options, &"multiple".into(), &JsValue::FALSE);
        let extensions = Array::new();
        for e in picker_extensions() {
            extensions.push(&e.into());
        }
        let accept = Object::new();
        let _ = Reflect::set(&accept, &"application/octet-stream".into(), &extensions);
        let entry = Object::new();
        let _ = Reflect::set(&entry, &"description".into(), &"Designs and CAD files".into());
        let _ = Reflect::set(&entry, &"accept".into(), &accept);
        let _ = Reflect::set(&options, &"types".into(), &Array::of1(&entry));
        options
    }

    /// A file read from a dialog's handle: a design lives at its disk path from now on (and
    /// keeps the handle); anything else is an upload to open or insert.
    pub fn arrive(handle: &FileSystemFileHandle, bytes: Vec<u8>) -> String {
        let name = handle.name();
        let p = if solidcraft_engine::io::is_design_path(&name) { register(handle) } else { format!("{}{name}", crate::files::UPLOAD) };
        vfs::insert(&p, bytes);
        p
    }

    // ---- writing ------------------------------------------------------------------------

    pub async fn write(path: &str, bytes: &[u8]) -> Result<(), String> {
        let (id, name) = parse(path).ok_or("not a file on the computer")?;
        let handle = handle_for(id).await.map_err(|e| format!("{name}: {e}"))?;
        write_handle(&handle, bytes).await.map_err(|e| format!("{name}: {e}"))
    }

    async fn write_handle(handle: &FileSystemFileHandle, bytes: &[u8]) -> Result<(), String> {
        ensure_readwrite(handle).await?;
        crate::files::write_handle(handle, bytes).await
    }

    async fn handle_for(id: &str) -> Result<FileSystemFileHandle, String> {
        if let Some(h) = HANDLES.with(|h| h.borrow().get(id).cloned()) {
            return Ok(h);
        }
        let h: FileSystemFileHandle = recall(id)
            .await?
            .and_then(|v| v.dyn_into().ok())
            .ok_or("the browser no longer remembers where this design was saved: use Save As to choose the file again")?;
        HANDLES.with(|m| m.borrow_mut().insert(id.to_string(), h.clone()));
        Ok(h)
    }

    /// Ask for write access if the browser doesn't hold it any more (after a reload): one prompt,
    /// from the click that asked for the save.
    async fn ensure_readwrite(handle: &FileSystemFileHandle) -> Result<(), String> {
        let options = Object::new();
        let _ = Reflect::set(&options, &"mode".into(), &"readwrite".into());
        for method in ["queryPermission", "requestPermission"] {
            let Some(f) = Reflect::get(handle, &method.into()).ok().and_then(|f| f.dyn_into::<Function>().ok()) else {
                // A browser without the permission calls hands out writable handles as they are.
                return Ok(());
            };
            let answer = f.call1(handle, &options).map_err(err)?;
            let state = JsFuture::from(Promise::resolve(&answer)).await.map_err(err)?;
            if state.as_string().as_deref() == Some("granted") {
                return Ok(());
            }
        }
        Err("the browser wasn't given permission to write the file: use Save As to choose it again".into())
    }

    // ---- IndexedDB: the handles, by id --------------------------------------------------

    /// The result of an IndexedDB request.
    async fn result(req: &IdbRequest) -> Result<JsValue, String> {
        let promise = Promise::new(&mut |resolve, reject| {
            let r = req.clone();
            let ok = Closure::once_into_js(move || {
                let _ = resolve.call1(&JsValue::NULL, &r.result().unwrap_or(JsValue::UNDEFINED));
            });
            let bad = Closure::once_into_js(move || {
                let _ = reject.call1(&JsValue::NULL, &"IndexedDB failed".into());
            });
            req.set_onsuccess(Some(ok.unchecked_ref()));
            req.set_onerror(Some(bad.unchecked_ref()));
        });
        JsFuture::from(promise).await.map_err(err)
    }

    async fn open_db() -> Result<IdbDatabase, String> {
        let factory = web_sys::window().ok_or("no window")?.indexed_db().map_err(err)?.ok_or("this browser has no IndexedDB")?;
        let request: IdbOpenDbRequest = factory.open_with_u32(&crate::channel::key(DB), 1).map_err(err)?;
        let target = request.clone();
        let upgrade = Closure::once_into_js(move || {
            if let Ok(db) = target.result().and_then(|r| r.dyn_into::<IdbDatabase>()) {
                let _ = db.create_object_store(STORE);
            }
        });
        request.set_onupgradeneeded(Some(upgrade.unchecked_ref()));
        result(&request).await?.dyn_into().map_err(|_| "no database".to_string())
    }

    fn store(db: &IdbDatabase, mode: IdbTransactionMode) -> Result<IdbObjectStore, String> {
        db.transaction_with_str_and_mode(STORE, mode).map_err(err)?.object_store(STORE).map_err(err)
    }

    /// Key of the time a handle was last used (the handle's own key is its id).
    fn stamp_key(id: &str) -> String {
        format!("at:{id}")
    }

    async fn remember(id: &str, handle: &FileSystemFileHandle) -> Result<(), String> {
        let db = open_db().await?;
        let store = store(&db, IdbTransactionMode::Readwrite)?;
        result(&store.put_with_key(handle, &id.into()).map_err(err)?).await?;
        result(&store.put_with_key(&js_sys::Date::now().into(), &stamp_key(id).into()).map_err(err)?).await.map(|_| ())
    }

    /// Note that the file was used now.
    async fn touch(id: &str) {
        let Ok(db) = open_db().await else { return };
        if let Ok(store) = store(&db, IdbTransactionMode::Readwrite)
            && let Ok(req) = store.put_with_key(&js_sys::Date::now().into(), &stamp_key(id).into())
        {
            let _ = result(&req).await;
        }
    }

    /// The ids of every remembered file.
    pub async fn known_ids() -> Result<Vec<String>, String> {
        let db = open_db().await?;
        let req = store(&db, IdbTransactionMode::Readonly)?.get_all_keys().map_err(err)?;
        let keys: Array = result(&req).await?.dyn_into().map_err(|_| "no keys".to_string())?;
        Ok(keys.iter().filter_map(|k| k.as_string()).filter(|k| !k.starts_with("at:")).collect())
    }

    async fn forget(ids: &[String]) -> Result<(), String> {
        let db = open_db().await?;
        let store = store(&db, IdbTransactionMode::Readwrite)?;
        for id in ids {
            result(&store.delete(&id.as_str().into()).map_err(err)?).await?;
            result(&store.delete(&stamp_key(id).into()).map_err(err)?).await?;
            HANDLES.with(|h| h.borrow_mut().remove(id));
        }
        Ok(())
    }

    /// Forget the remembered files nothing refers to any more (`keep`: the ids the recent designs
    /// and the autosave name), once they have gone unused for a long while.
    pub fn prune(keep: std::collections::HashSet<String>) {
        spawn_local(async move {
            let r = async {
                // A transaction ends when the page awaits anything but its own requests, so each
                // step opens its own.
                let known = known_ids().await?;
                let db = open_db().await?;
                let reading = store(&db, IdbTransactionMode::Readonly)?;
                let mut ids = Vec::new();
                for id in known {
                    let at = result(&reading.get(&stamp_key(&id).into()).map_err(err)?).await?.as_f64();
                    ids.push((id, at));
                }
                let plan = plan_prune(&ids, &keep, js_sys::Date::now(), HANDLE_MAX_AGE_MS);
                for id in &plan.stamp {
                    touch(id).await;
                }
                forget(&plan.delete).await
            };
            if let Err(e) = r.await {
                log::warn!("remembered files weren't tidied: {e}");
            }
        });
    }

    /// Open a design remembered from an earlier session (a recent one, after a reload): ask once
    /// for access to the file (call in the click), read it into the engine's files and queue it
    /// to open. A file that is gone is forgotten and dropped from the recent designs.
    pub fn restore(files: &Rc<Files>, path: &str, on_opened: Option<Box<dyn FnOnce()>>) {
        let Some((id, name)) = parse(path) else { return };
        let (files, path, id, name) = (files.clone(), path.to_string(), id.to_string(), name.to_string());
        spawn_local(async move {
            let r = async {
                let handle = handle_for(&id).await?;
                ensure_readwrite(&handle).await?;
                read_handle(&handle).await
            };
            match r.await {
                Ok(bytes) => {
                    vfs::insert(&path, bytes);
                    files.opened.borrow_mut().push(path);
                    files.wake();
                    touch(&id).await;
                    if let Some(done) = on_opened {
                        done();
                    }
                }
                Err(e) => {
                    let gone = e.contains("NotFoundError") || e.contains("could not be found") || e.contains("no longer remembers");
                    if gone {
                        let _ = forget(std::slice::from_ref(&id)).await;
                        files.disk_known.borrow_mut().remove(&id);
                        files.gone.borrow_mut().push(path);
                        files.say(format!("{name} isn't where it was saved any more"), true);
                    } else {
                        files.say(format!("{name}: {e}"), true);
                    }
                }
            }
        });
    }

    /// Find the recent designs that are a newer entry's file on the computer (the same file picked
    /// twice gets two handles) and queue them to drop from the list (#23033). Only entries with the
    /// same name are compared; a handle the browser no longer has counts as another file.
    pub fn find_same_files(files: &Rc<Files>, recent: Vec<String>) {
        let pairs = same_name_pairs(&recent);
        if pairs.is_empty() {
            return;
        }
        let files = files.clone();
        spawn_local(async move {
            let mut same = std::collections::HashSet::new();
            for (a, b) in pairs {
                let (Ok(first), Ok(second)) = (handle_for(&a).await, handle_for(&b).await) else { continue };
                let first: &FileSystemHandle = first.as_ref();
                if JsFuture::from(first.is_same_entry(second.as_ref())).await.is_ok_and(|v| v.as_bool() == Some(true)) {
                    same.insert((a, b));
                }
            }
            let repeats = same_file_repeats(&recent, |a, b| same.contains(&(a.to_string(), b.to_string())));
            if !repeats.is_empty() {
                files.same_file.borrow_mut().extend(repeats);
                files.wake();
            }
        });
    }

    async fn recall(id: &str) -> Result<Option<JsValue>, String> {
        let db = open_db().await?;
        let req = store(&db, IdbTransactionMode::Readonly)?.get(&id.into()).map_err(err)?;
        Ok(Some(result(&req).await?).filter(|v| !v.is_undefined()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_download_choice_covers_sharing_and_acknowledged_storage() {
        // A fine pointer always takes the plain path. A coarse one offers sharing only for the very
        // file the browser said it can share; otherwise the text says whether a copy was kept.
        for other in [false, true] {
            for kept in [false, true] {
                assert_eq!(download_choice(false, other, kept), DownloadChoice::Plain);
            }
            assert_eq!(download_choice(true, true, other), DownloadChoice::Share);
            assert_eq!(download_choice(true, false, other), DownloadChoice::Browser { kept: other });
        }
    }

    #[test]
    fn mobile_download_texts_never_claim_delivery_or_unacknowledged_storage() {
        solidcraft_ui_egui::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        for (can_share, kept, expected) in [
            (
                true,
                false,
                "Handed Plate.sc to the browser. A browser inside another app may drop the download. Share it to save it to Files or send it on.",
            ),
            (
                false,
                true,
                "Handed Plate.sc to the browser. A browser inside another app may drop the download. Open SolidCraft in Safari or Chrome itself to download it. A copy is kept in Files in this browser.",
            ),
            (
                false,
                false,
                "Handed Plate.sc to the browser. A browser inside another app may drop the download. Open SolidCraft in Safari or Chrome itself to download it. Could not keep a copy in Files in this browser: quota. Keep this page open.",
            ),
        ] {
            assert_eq!(download_choice(true, can_share, kept).text("Plate.sc", "quota"), expected);
        }
    }

    #[test]
    fn desktop_download_text_is_exactly_the_existing_confirmation() {
        // Desktop still reports exactly the old sentence, without browser/mobile advice.
        for can_share in [false, true] {
            for kept in [false, true] {
                assert_eq!(download_choice(false, can_share, kept).text("Plate.sc", "quota"), "Downloaded Plate.sc");
            }
        }
    }

    #[test]
    fn mobile_download_translations_preserve_the_file_name_and_storage_refusal() {
        solidcraft_ui_egui::i18n::install();
        // Each required language must keep the supplied name and the actual storage error.
        for language in ["en", "ar", "he", "ja", "vi", "zh", "de", "ko"] {
            let _language = solidcraft_ui_text::scope(language);
            for can_share in [false, true] {
                for kept in [false, true] {
                    let text = download_choice(true, can_share, kept).text("Plate.sc", "QuotaExceededError");
                    assert!(text.contains("Plate.sc"), "{language}: {text}");
                    assert_eq!(text.contains("QuotaExceededError"), !can_share && !kept, "{language}: {text}");
                    assert!(!text.contains("{name}") && !text.contains("{error}"));
                }
            }
        }
    }

    #[test]
    fn mobile_download_only_share_cancellation_is_silent() {
        assert!(share_cancelled("AbortError"));
        for error in ["NotAllowedError", "TypeError", "DataError", "InvalidStateError", ""] {
            assert!(!share_cancelled(error));
        }
    }

    #[test]
    fn files_that_only_pass_through_are_let_go_oldest_first() {
        let drop = |files: &[(u64, &str, u64)]| passing_to_drop(files.iter().map(|(at, p, n)| (*at, p.to_string(), *n)).collect(), 100);
        assert!(drop(&[]).is_empty());
        assert!(drop(&[(1, "/upload/z.stl", 40)]).is_empty());
        assert!(drop(&[(2, "/upload/a.stl", 40), (1, "/upload/z.stl", 40)]).is_empty());
        // 120 bytes, all seen for the first time: the first one in goes, not the first by name.
        assert_eq!(drop(&[(3, "/downloads/b.stl", 40), (2, "/upload/a.stl", 40), (1, "/upload/z.stl", 40)]), ["/upload/z.stl"]);
        // One larger than the limit stays while it is the newest, and takes the others' place.
        assert_eq!(
            drop(&[(3, "/downloads/b.stl", 40), (2, "/upload/a.stl", 40), (4, "/upload/large.step", 500)]),
            ["/upload/a.stl", "/downloads/b.stl"]
        );
        // Written again, a file is the newest: the one exported in between goes.
        assert!(drop(&[(1, "/downloads/a.step", 10), (2, "/downloads/b.step", 20)]).is_empty());
        assert_eq!(drop(&[(3, "/downloads/a.step", 90), (2, "/downloads/b.step", 20)]), ["/downloads/b.step"]);
    }

    #[test]
    fn only_exports_and_imported_geometry_pass_through() {
        for path in ["/downloads/part.step", "/upload/part.stl", "/upload/part.STEP", "/upload/scene.bin"] {
            assert!(passes_through(path), "{path}");
        }
        for path in [
            "/upload/part.sc",
            "/downloads/part.sc",
            "/upload/sky.hdr",
            "/upload/photo.png",
            "/opfs/part.sc",
            "/disk/18f-2a/part.sc",
            "/linked/part.stl",
        ] {
            assert!(!passes_through(path), "{path}");
        }
    }

    /// A renamed design is refused a name the browser's storage can't hold or the app keeps for
    /// its own files, so the rename can't lose it.
    #[test]
    fn a_stored_design_is_refused_names_that_are_not_its_own() {
        let reserved = ["recovery.sc", "recovery.json"];
        let (kept, kept_meta) = (crate::keep::design_file("p1-a1"), crate::keep::meta_file("p1-a1"));
        for name in ["", "a/b.sc", "a\\b.sc", ".", "..", "recovery.sc", "recovery.json", &kept, &kept_meta] {
            assert!(stored_name_refusal(name, &reserved).is_some(), "`{name}` is refused");
        }
        assert!(stored_name_refusal(&"x".repeat(201), &reserved).is_some(), "a name past 200 bytes is refused");
        for name in ["Bracket v2.sc", "..sc", ".hidden.sc", "recovery copy.sc", "keep-notes.sc"] {
            assert_eq!(stored_name_refusal(name, &reserved), None, "`{name}` is a design's own name");
        }
    }

    /// Save As into the browser's storage and a design brought in from the computer take their
    /// name from the design: one the storage can't hold, or one SolidCraft keeps for its own
    /// files, would fail to save, or be taken for the autosave and deleted with it.
    #[test]
    fn a_design_is_stored_under_a_name_of_its_own() {
        let kept = crate::keep::design_file("p1-a1");
        for (given, stored) in [
            ("1/4 bracket.sc", "1-4 bracket.sc"),
            ("a\\b.sc", "a-b.sc"),
            ("recovery.sc", "recovery design.sc"),
            ("recovery.solidcraft", "recovery design.solidcraft"),
            ("recovery.json", "recovery design.json"),
            (kept.as_str(), "keep-p1-a1 design.sc"),
            ("Bracket.sc", "Bracket.sc"),
            ("recovery.scprt", "recovery.scprt"),
            ("keep-notes.sc", "keep-notes.sc"),
        ] {
            assert_eq!(stored_name(given), stored, "{given}");
            let path = format!("{OPFS_PREFIX}{}", stored_name(given));
            assert_eq!(design_save_route(&path), Ok(WriteTo::Opfs), "{given} is saved");
        }
        for own in ["recovery.sc", "recovery.json", "recovery.solidcraft", kept.as_str()] {
            assert!(design_save_route(&format!("{OPFS_PREFIX}{own}")).is_err(), "a design is never saved over {own}");
        }
    }

    /// #35267: an export to `/opfs/recovery.sc` replaced the recovered design.
    #[test]
    fn a_command_does_not_write_the_files_the_app_keeps_for_itself() {
        let (kept, kept_meta) = (crate::keep::design_file("p1-a1"), crate::keep::meta_file("p1-a1"));
        for name in ["recovery.sc", "recovery.json", "recovery.solidcraft", &kept, &kept_meta] {
            assert!(own_file_refusal(&format!("{OPFS_PREFIX}{name}")).is_some_and(|why| why.contains(name)), "`{name}` is refused");
        }
        // Only those names, and only in the browser's storage.
        for path in [
            "/opfs/plate.sc",
            "/opfs/recovery design.sc",
            "/opfs/keep-notes.sc",
            "/downloads/recovery.sc",
            "/upload/recovery.sc",
            "/disk/18f-2a/recovery.sc",
        ] {
            assert_eq!(own_file_refusal(path), None, "{path}");
        }
    }

    /// The browser's storage has no dialog to ask before a file is replaced, and every new
    /// design is named Untitled: Save As takes a name only its own file has.
    #[test]
    fn save_as_does_not_replace_another_stored_design() {
        let stored = ["/opfs/Untitled.sc", "/opfs/Untitled (2).sc", "/opfs/Bracket.sc"].map(String::from);
        let taken = |path: &str| stored.iter().any(|s| s == path);
        assert_eq!(save_as_path("Untitled.sc", &[], taken), "/opfs/Untitled (3).sc");
        assert_eq!(save_as_path("Plate.sc", &[], taken), "/opfs/Plate.sc");
        // The design's own file, and a drawing's, are saved over.
        let own = ["/opfs/Bracket.sc".to_string()];
        assert_eq!(save_as_path("Bracket.sc", &own, taken), "/opfs/Bracket.sc");
        assert_eq!(save_as_path("Untitled.sc", &own, taken), "/opfs/Untitled (3).sc");
    }

    /// A file another tab stored is not in this tab's list: Save As looks in the storage itself.
    #[test]
    fn save_as_does_not_replace_a_design_another_tab_stored() {
        fn now<T>(future: impl std::future::Future<Output = T>) -> T {
            let mut context = std::task::Context::from_waker(std::task::Waker::noop());
            match std::pin::pin!(future).poll(&mut context) {
                std::task::Poll::Ready(out) => out,
                std::task::Poll::Pending => panic!("the lookup here never waits"),
            }
        }
        let others = ["/opfs/Untitled.sc", "/opfs/Untitled (2).sc", "/opfs/Bracket.sc"];
        let stored = |path: String| std::future::ready(Ok::<_, String>(others.contains(&path.as_str())));
        let unlisted = |_: &str| false;
        assert_eq!(now(unused_save_path("Untitled.sc", &[], unlisted, stored)).as_deref(), Ok("/opfs/Untitled (3).sc"));
        assert_eq!(now(unused_save_path("Plate.sc", &[], unlisted, stored)).as_deref(), Ok("/opfs/Plate.sc"));
        let own = ["/opfs/Bracket.sc".to_string()];
        assert_eq!(now(unused_save_path("Bracket.sc", &own, unlisted, stored)).as_deref(), Ok("/opfs/Bracket.sc"));
        let listed = |path: &str| path == "/opfs/Untitled (3).sc";
        assert_eq!(now(unused_save_path("Untitled.sc", &[], listed, stored)).as_deref(), Ok("/opfs/Untitled (4).sc"));
        let blocked = |_: String| std::future::ready(Err::<bool, _>("blocked".to_string()));
        assert_eq!(now(unused_save_path("Plate.sc", &[], unlisted, blocked)), Err("blocked".to_string()));
    }

    /// While A.sc is being renamed to C.sc, nothing else may rename to or from either name, or
    /// save to either: a second rename to C.sc would store over the first and remove both
    /// originals, and a save to A.sc would bring it back after the rename removes it.
    #[test]
    fn a_rename_being_stored_holds_both_its_names() {
        let pending = [("A.sc".to_string(), "C.sc".to_string())];
        assert!(rename_waits(&pending, "B.sc", "C.sc").is_some(), "a second rename to the same name");
        assert!(rename_waits(&pending, "C.sc", "D.sc").is_some(), "renaming the copy before it is stored");
        assert!(rename_waits(&pending, "A.sc", "D.sc").is_some(), "renaming the original again");
        assert!(rename_waits(&pending, "B.sc", "A.sc").is_some(), "taking the original's name");
        assert_eq!(rename_waits(&pending, "B.sc", "D.sc"), None, "other designs rename freely");
        assert!(save_waits(&pending, "A.sc").is_some() && save_waits(&pending, "C.sc").is_some());
        assert_eq!(save_waits(&pending, "B.sc"), None);
        assert_eq!((rename_waits(&[], "A.sc", "C.sc"), save_waits(&[], "A.sc")), (None, None), "nothing pending");
    }

    #[test]
    fn a_file_picked_twice_is_listed_once_under_its_newest_entry() {
        // #23033: the same file opened twice from the computer has two handles, so two paths.
        let recent: Vec<String> = ["/disk/b/Flute key.sc", "/opfs/Flute key.sc", "/disk/a/Flute key.sc", "/disk/c/Other.sc", "/disk/d/Flute key.sc"]
            .map(String::from)
            .into();
        assert_eq!(
            same_name_pairs(&recent),
            [("b", "a"), ("b", "d"), ("a", "d")].map(|(x, y)| (x.to_string(), y.to_string())),
            "only disk entries with the same name are compared"
        );
        // b and a are one file; d is another file of that name somewhere else.
        let same = |x: &str, y: &str| (x, y) == ("b", "a");
        assert_eq!(same_file_repeats(&recent, same), [("/disk/b/Flute key.sc".to_string(), "/disk/a/Flute key.sc".to_string())]);
        // Nothing is one file when the handles say no.
        assert!(same_file_repeats(&recent, |_, _| false).is_empty());
    }

    /// A design renamed to `part.step` or `part.scdwg` no longer opens: it is read as what its
    /// new name says.
    #[test]
    fn a_renamed_design_or_drawing_keeps_its_kind() {
        for to in ["part.step", "part.STL", "part.dxf", "part.scdwg", "part v2", "part v1.2"] {
            assert!(rename_kind_refusal("part.sc", to).is_some(), "a design is not renamed to {to}");
        }
        for to in ["other.sc", "OTHER.SC", "other.scprt", "other.scasm", "other.solidcraft", "other.json"] {
            assert_eq!(rename_kind_refusal("part.sc", to), None, "{to} is a design's name");
        }
        assert!(rename_kind_refusal("plate.scdwg", "plate.sc").is_some(), "a drawing is not renamed to a design");
        assert_eq!(rename_kind_refusal("plate.scdwg", "sheet.scdwg"), None);
        assert_eq!(rename_kind_refusal("notes.txt", "notes"), None, "other files take any name");
    }

    #[test]
    fn a_disk_path_round_trips_its_handle_id_and_name() {
        let p = path("18f-2a", "Bracket v2.solidcraft");
        assert_eq!(p, "/disk/18f-2a/Bracket v2.solidcraft");
        assert_eq!(parse(&p), Some(("18f-2a", "Bracket v2.solidcraft")));
    }

    #[test]
    fn only_disk_paths_parse() {
        for not in [
            "/opfs/a.solidcraft",
            "/downloads/a.step",
            "/upload/a.step",
            "/disk/",
            "/disk/id",
            "/disk/id/",
            "/disk//a",
            "/disk/id/x/y",
            "a.solidcraft",
        ] {
            assert_eq!(parse(not), None, "{not}");
        }
    }

    /// Designs already stored in OPFS (and the recovery files) keep saving to OPFS under their own
    /// names, whether or not the browser can write to the disk.
    #[test]
    fn writes_to_opfs_paths_still_go_to_opfs() {
        for p in ["/opfs/Bracket.solidcraft", "/opfs/Bracket (2).solidcraft", "/opfs/recovery.solidcraft", "/opfs/recovery.json", "/opfs/old.sc"] {
            assert_eq!(route(p), WriteTo::Opfs, "{p}");
        }
        // A design opened from OPFS saves to its own path; only a Save As can pick the disk.
        assert_eq!(save_target(false, true), SaveTarget::Browser);
        assert_eq!(route(&format!("{OPFS_PREFIX}Bracket.solidcraft")), WriteTo::Opfs);
        assert_eq!(route("/disk/18f-2a/Bracket.solidcraft"), WriteTo::Disk);
        assert_eq!(route("/downloads/part.step"), WriteTo::Download);
        assert_eq!(route("/upload/part.step"), WriteTo::Memory);
        // The temporary folder (a screenshot without a path, #7192) stays in memory.
        assert_eq!(route(&format!("{}/solidcraft-shot.png", solidcraft_engine::io::vfs::BROWSER_TEMP)), WriteTo::Memory);
    }

    #[test]
    fn design_saves_require_persistent_routes() {
        for path in ["/x/y.sc", "/upload/part.sc", "/tmp/script.sc", "/disk/", "/disk/id/folder/part.sc", "/opfs/folder/part.sc", "/opfs/"] {
            assert!(design_save_route(path).is_err(), "{path}");
        }
        for (path, target) in [("/opfs/part.sc", WriteTo::Opfs), ("/downloads/part.sc", WriteTo::Download), ("/disk/18f-2a/part.sc", WriteTo::Disk)] {
            assert_eq!(design_save_route(path), Ok(target));
        }
        // The disk writer must still check whether a syntactically valid handle
        // is actually remembered. Do not reject handles just because they have
        // not yet been recalled from IndexedDB.
        assert_eq!(design_save_route("/disk/unknown/part.sc"), Ok(WriteTo::Disk));
    }

    #[test]
    fn only_unreferenced_handles_unused_for_long_are_forgotten() {
        let keep: std::collections::HashSet<String> = ["recent".to_string()].into();
        let day = 24.0 * 3600.0 * 1000.0;
        let now = 1000.0 * day;
        let ids = vec![
            ("recent".to_string(), Some(now - 200.0 * day)),
            ("old".to_string(), Some(now - 100.0 * day)),
            ("fresh".to_string(), Some(now - 5.0 * day)),
            ("unstamped".to_string(), None),
        ];
        let plan = plan_prune(&ids, &keep, now, HANDLE_MAX_AGE_MS);
        assert_eq!(plan, PrunePlan { delete: vec!["old".to_string()], stamp: vec!["unstamped".to_string()] });
        assert_eq!(plan_prune(&[], &keep, now, HANDLE_MAX_AGE_MS), PrunePlan::default());
    }

    #[test]
    fn handle_ids_differ_by_time_and_by_chance() {
        assert_ne!(make_id(1, 5), make_id(2, 5));
        assert_ne!(make_id(1, 5), make_id(1, 6));
        assert!(!make_id(0, 0).contains('/'));
    }

    /// Save As: a design goes to the disk where the browser can pick files and to the browser's
    /// storage where it cannot (today's behaviour); an export is a download either way.
    #[test]
    fn save_as_chooses_between_the_disk_the_browsers_storage_and_a_download() {
        assert_eq!(save_target(true, true), SaveTarget::Disk);
        assert_eq!(save_target(false, true), SaveTarget::Browser);
        assert_eq!(save_target(true, false), SaveTarget::Download);
        assert_eq!(save_target(false, false), SaveTarget::Download);
    }

    #[test]
    fn only_design_opens_use_the_disk_dialog() {
        assert!(opens_design(&[]));
        assert!(opens_design(&["sc"]));
        assert!(opens_design(&["solidcraft"]));
        assert!(!opens_design(&["step", "stp"]));
        assert!(!opens_design(&["json"]));
    }

    /// Insert DXF or SVG, images and other non-design files get a file input that offers their
    /// types in every browser (#2052); designs keep the disk dialog or the browser's files.
    #[test]
    fn opens_of_other_files_use_a_file_input_for_their_types() {
        assert_eq!(open_route(true, &["dxf"]), OpenRoute::Upload);
        assert_eq!(open_route(false, &["png", "jpg", "jpeg"]), OpenRoute::Upload);
        assert_eq!(open_route(true, &[]), OpenRoute::Disk);
        assert_eq!(open_route(false, &["solidcraft"]), OpenRoute::Panel);
        assert_eq!(accept_list(&["dxf"]), ".dxf");
        assert_eq!(accept_list(&["png", ".JPG", "", "jpeg"]), ".png,.jpg,.jpeg");
        assert_eq!(accept_list(&[]), "");
        let creo = accept_list(&["prt"]);
        assert!(creo.starts_with(".prt,.prt.1,.prt.2,") && creo.ends_with(",.prt.99"), "{creo}");
        let mixed = accept_list(&["prt", "asm", "step.gz"]);
        assert!(mixed.starts_with(".prt,.asm,.step.gz,.prt.1,.prt.2,") && mixed.ends_with(",.asm.99"), "{mixed}");
        assert!(upload_limit(&["png", "jpg", "jpeg"]).is_some());
        assert_eq!(upload_limit(&["dxf"]), None);
    }

    /// #7328: the disk picker offers what the browser build opens, from the registry: IGES and
    /// point clouds too, designs first, and only extensions the picker accepts.
    #[test]
    fn the_disk_picker_offers_what_the_browser_build_opens() {
        let offered = picker_extensions();
        let designs: Vec<String> = solidcraft_engine::io::DESIGN_EXTS.iter().map(|e| format!(".{e}")).collect();
        assert_eq!(offered.get(..designs.len()), Some(designs.as_slice()), "designs first: {offered:?}");
        for e in [".json", ".step", ".igs", ".iges", ".fcstd", ".3dm", ".ply", ".e57", ".usdz", ".dxf", ".svg", ".prt", ".prt.3", ".asm.12"] {
            assert!(offered.iter().any(|x| x == e), "{e} missing from {offered:?}");
        }
        assert!(!offered.iter().any(|x| x.starts_with(".kicad")), "the picker refuses `_`: {offered:?}");
        for e in &offered {
            assert!(e.len() <= 16 && !e.ends_with('.'), "{e}");
            assert!(e.bytes().skip(1).all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'.'), "{e}");
        }
        let once: std::collections::BTreeSet<_> = offered.iter().collect();
        assert_eq!(once.len(), offered.len(), "no duplicates in {offered:?}");
        // A dialog shows the start of the list, so no named format is behind Creo's versions (#45600).
        let place = |ext: &str| offered.iter().position(|x| x.strip_prefix('.') == Some(ext));
        let first_version = place("prt.1").min(place("asm.1"));
        for e in solidcraft_engine::io::formats::open_extensions(true) {
            assert!(place(e) < first_version, "{e} is behind a version in {offered:?}");
        }
    }

    /// An iPhone or iPad greys out a `.solidcraft` design the `accept` list names, as it knows no
    /// type for that extension, so its inputs offer every file; other devices keep the list (#6977).
    #[test]
    fn file_inputs_on_an_iphone_or_ipad_offer_every_file() {
        let iphone =
            "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Safari/605.1.15";
        let chrome_ios = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/138.0.7204.156 Mobile/15E148 Safari/604.1";
        let chrome = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";
        assert!(apple_touch(iphone, 5));
        assert!(apple_touch(chrome_ios, 5), "every browser on iOS has the same picker");
        assert!(apple_touch(mac, 5), "an iPad presents itself as a Mac");
        assert!(!apple_touch(mac, 0), "a Mac has no touch screen");
        assert!(!apple_touch(chrome, 10), "a touch screen elsewhere filters as before");
        assert!(!apple_touch("", 0), "hostile input is just not an iPhone");
        let designs = ["solidcraft", "json", "step"];
        assert_eq!(input_accept(&designs, true), "");
        assert_eq!(input_accept(&designs, false), ".solidcraft,.json,.step");
    }

    #[test]
    fn the_save_dialog_offers_the_type_of_the_name() {
        assert_eq!(save_type("Plate.sc").2, ".sc");
        assert_eq!(save_type("Plate.JSON").2, ".json");
        assert_eq!(save_type("Plate").2, ".sc");
        // A design opened under an older extension keeps it.
        assert_eq!(save_type("Plate.solidcraft").2, ".solidcraft");
        // A linked design file keeps its extension and says what it holds.
        assert_eq!(save_type("Plate.SCPRT"), ("SolidCraft Part", "application/octet-stream", ".scprt".to_string()));
        assert_eq!(save_type("Frame.scasm"), ("SolidCraft Assembly", "application/octet-stream", ".scasm".to_string()));
        assert_eq!(save_type("Frame.scdwg"), ("SolidCraft Drawing", "application/octet-stream", ".scdwg".to_string()));
    }

    #[test]
    fn closing_a_dialog_is_not_an_error() {
        assert!(is_abort("AbortError"));
        assert!(!is_abort("NotAllowedError"));
        assert!(!is_abort("SecurityError"));
    }

    /// #28017: the browser refusing its save dialog falls back to a download, while closing the
    /// dialog stays a cancel and any other failure stays an error to show.
    #[test]
    fn a_refused_save_dialog_falls_back_to_a_download() {
        use PickerError::{Cancelled, Failed, Refused};
        assert_eq!(picker_error("NotAllowedError"), Refused);
        assert_eq!(picker_error("SecurityError"), Refused);
        assert_eq!(picker_error("AbortError"), Cancelled);
        assert_eq!(picker_error("InvalidStateError"), Failed);
        assert_eq!(picker_error(""), Failed);

        let drawing = format!("Plan.{}", solidcraft_engine::io::DRAWING_EXT);
        for name in ["Untitled.sc", "Plate.solidcraft", "Frame.scprt", "Frame.scasm", drawing.as_str()] {
            let path = refused_save_path(name);
            assert_eq!(path, format!("/downloads/{name}"));
            assert_eq!(route(&path), WriteTo::Download, "{name} is a download");
            assert_eq!(design_save_route(&path), Ok(WriteTo::Download), "{name} is saved as a download");
        }
    }
}
