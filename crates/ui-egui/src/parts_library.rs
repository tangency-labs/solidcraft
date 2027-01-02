//! The parts library: a shared panel (docked at the view's left by default; it docks, floats and
//! pops out as the Browser does) with the designs and parts in a folder on this computer or a
//! server share, each shown by its picture and name. Drag one into the view to put it in the open
//! design: a SolidCraft design becomes a linked component (an occurrence placed where it is
//! dropped, as Insert Design makes), a STEP or mesh file is imported (as Insert STEP or Insert
//! Mesh). Folders open in place; double-click a part to open it on its own. The app bar's
//! documents button (`|||`, left of File) shows and hides the panel in the left-hand place the
//! old documents browser had; it remembers its folder, the subfolder last browsed into and the card
//! size. The shared panel host owns its title, close, collapse and placement. Built from kit pieces
//! only (#8206).

use cad_geom::det::DetMath;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cad_values::Vec3;
use serde_json::json;
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::prefs::{LibrarySize, LibrarySort};
use crate::ui_kit::{Container, PartCard, PartCardSize, PartFace, Surface};
use solidcraft_theme::Tokens;

/// Most entries listed from one folder (a share can hold thousands).
const MAX_ENTRIES: usize = 2000;
/// A folder's listing is read again after this long (ms), so a share's new parts show up.
const RESCAN_MS: f64 = 15_000.0;
/// The panel's default width, and the room its list keeps clear on the right for the scroll bar.
pub(crate) const CARD_WIDTH: f32 = 324.0;
const SCROLL_BAR: f32 = 14.0;
const CARD_STRETCH: f32 = 1.25;
/// Placeholder cards drawn while a folder is read.
const PLACEHOLDERS: usize = 6;

/// A List entry's width in a wide panel's row: enough for most names, several in view at once.
const LIST_ENTRY_WIDTH: f32 = 180.0;
/// The least room for the search field beside the folder: with less, it has its own row, as it
/// normally does at the panel's default width.
const SEARCH_WIDTH: f32 = 160.0;
/// How long the cards slide when the columns change (s).
const SLIDE: f64 = 0.22;
/// A body this many times wider than tall lays the cards out in one scrolling row, as when the
/// panel is docked along the bottom: a grid there would show a sliver of one or two rows.
const WIDE_RATIO: f32 = 1.5;

/// Whether a body `width` by `height` is wide enough for the cards in one row.
fn wide(width: f32, height: f32) -> bool {
    width > WIDE_RATIO * height
}

/// The library's outer rect in its panel, last frame's layout; `None` before the host has one.
fn panel_outer(app: &SolveApp) -> Option<egui::Rect> {
    let frame = app.universal_panel_frame()?;
    frame.layout.sections.iter().find(|s| s.instance.0 == "parts-library").map(|s| crate::panel_runtime::egui_rect(s.outer))
}

/// The cards' grid in a list `room` wide: the size's own card width, as many columns as fit,
/// centred. Or, when `single_row`, every card in one row at the size's own width, scrolled across.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    size: PartCardSize,
    columns: usize,
    width: f32,
    /// The first column's left, from the list's left.
    left: f32,
    /// The gap between rows.
    rows_gap: f32,
    single_row: bool,
}

impl Grid {
    fn new(size: PartCardSize, room: f32, rows_gap: f32) -> Self {
        let columns = size.columns_in(room);
        // Cards widen a little to take up the room left beside the last column, so a careless panel
        // width doesn't leave wide side margins; past that much, the next column comes in instead.
        let fill = (room - PartCardSize::gap() * (columns - 1) as f32) / columns as f32;
        let width = fill.min(size.width() * CARD_STRETCH).max(Tokens::get().space_24.min(size.width()));
        let span = width * columns as f32 + PartCardSize::gap() * (columns - 1) as f32;
        Grid { size, columns, width, left: ((room - span) / 2.0).max(0.0), rows_gap, single_row: false }
    }

    /// `count` cards across one row, at the size's own width.
    fn one_row(size: PartCardSize, count: usize) -> Self {
        Grid { size, columns: count, width: size.width(), left: 0.0, rows_gap: 0.0, single_row: true }
    }

    /// The row's width from its left card's left to its right card's right.
    fn span(&self) -> f32 {
        self.width * self.columns as f32 + PartCardSize::gap() * (self.columns - 1) as f32
    }

    fn row(&self) -> f32 {
        self.size.height() + self.rows_gap
    }

    /// Card `i`'s top left, from the list's top left.
    fn at(&self, i: usize) -> egui::Vec2 {
        let column = i % self.columns;
        egui::vec2(self.left + column as f32 * (self.width + PartCardSize::gap()), (i / self.columns) as f32 * self.row())
    }

    /// The same cards across, whatever the room left over.
    fn same_columns(&self, other: &Grid) -> bool {
        self.size == other.size && self.columns == other.columns
    }
}

/// Where card `i` is drawn `t` (0..1) into a slide from `from` to `to`, and how opaque. A card that
/// keeps its column moves from its old place to its new one; a card that changes column slides
/// in from the right at its new row (so a new column comes in from the right, and the column
/// that goes slides back into the first).
fn slid(from: &Grid, to: &Grid, i: usize, t: f32, room: f32) -> (egui::Vec2, f32) {
    let e = 1.0 - (1.0 - t.clamp(0.0, 1.0)).det_powi(3);
    let end = to.at(i);
    if i % from.columns == i % to.columns { (from.at(i) + (end - from.at(i)) * e, 1.0) } else { (egui::vec2(room + (end.x - room) * e, end.y), e) }
}

/// The card size of `size`, `None` for List.
fn card_size(size: LibrarySize) -> Option<PartCardSize> {
    match size {
        LibrarySize::Small => Some(PartCardSize::Small),
        LibrarySize::Medium => Some(PartCardSize::Medium),
        LibrarySize::Large => Some(PartCardSize::Large),
        LibrarySize::List => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    Design,
    Step,
    Mesh,
}

impl Kind {
    fn of(path: &Path) -> Option<Kind> {
        if path.to_str().is_some_and(solidcraft_engine::io::is_step_file_path) {
            return Some(Kind::Step);
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            e if solidcraft_engine::io::DESIGN_EXTS.contains(&e) => Kind::Design,
            _ if solidcraft_engine::io::formats::target_of(&format!("a.{ext}")) == Some(solidcraft_engine::io::formats::ImportTarget::Mesh) => {
                Kind::Mesh
            }
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    /// A folder's designs and parts, those in its subfolders included.
    pub count: usize,
    /// The file's last modification, for the date sorts (#23334); None when it can't be read.
    pub modified: Option<std::time::SystemTime>,
    /// The file's length in bytes (0 for a folder or when it can't be read).
    pub len: u64,
}

impl Entry {
    /// What the card's picture is drawn from: the file's modification time and length.
    fn stamp(&self) -> Stamp {
        (self.modified, self.len)
    }
}

/// A file as the listing found it: its modification time and length. A picture drawn for one
/// stamp is not the picture of the file written again since.
type Stamp = (Option<std::time::SystemTime>, u64);

/// A drawn picture of a part, with the file's stamp it was asked for.
#[cfg(not(target_arch = "wasm32"))]
type Drawn = (String, Stamp, Option<crate::ui_kit::PreviewImage>);

/// What a card carries while it is dragged.
#[derive(Clone, Debug)]
pub struct Dragged(pub PathBuf);

type Listing = (PathBuf, Result<Vec<Entry>, String>);

#[derive(Default)]
pub struct LibraryState {
    /// The folder being shown: the library folder or one inside it.
    pub current: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub error: Option<String>,
    pub filter: String,
    /// The card picked last (a click), drawn with the accent edge.
    pub selected: Option<PathBuf>,
    /// Where the panel's body was painted this frame (cleared each tick): a part let go over it is
    /// not dropped in the view it lies over, and Ctrl+F or `/` over it focuses the search.
    pub(crate) shown: Option<egui::Rect>,
    listed: Option<(PathBuf, f64)>,
    #[cfg(not(target_arch = "wasm32"))]
    listing: Option<std::sync::mpsc::Receiver<Listing>>,
    thumbs: HashMap<String, Option<crate::ui_kit::PreviewTextures>>,
    /// The file's stamp each picture in `thumbs` (or queued for it) was asked for, by path: a
    /// file listed since with another time or length is drawn again, as one being copied in
    /// when it was first listed, or saved again from the app.
    drawn: HashMap<String, Stamp>,
    queued: Vec<String>,
    /// The card grid drawn last frame, and the slide from the grid before it.
    grid: Option<Grid>,
    /// Whether last frame drew the List size as entries side by side in a wide panel's row.
    list_row: bool,
    slide: Option<(Grid, f64)>,
    #[cfg(not(target_arch = "wasm32"))]
    pictures: Option<std::sync::mpsc::Receiver<Drawn>>,
    #[cfg(not(target_arch = "wasm32"))]
    slow_pictures: Vec<std::sync::mpsc::Receiver<Drawn>>,
}

/// Read a folder: its subfolders, then its designs and parts (hidden files left out). The entries
/// come back in name order with the folders first; the panel orders them again by the sort
/// preference (#23334).
pub fn list(dir: &Path) -> Result<Vec<Entry>, String> {
    if dir.ancestors().any(|p| p.join("generator.toml").is_file()) {
        return Ok(Vec::new());
    }
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for item in read.flatten().take(MAX_ENTRIES * 4) {
        let path = item.path();
        let name = item.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name.starts_with('~') {
            continue;
        }
        // A linked folder (a symlink, a junction) is listed as the folder it points to.
        let is_dir = item.file_type().map(|t| if t.is_symlink() { path.is_dir() } else { t.is_dir() }).unwrap_or(false);
        if is_dir && path.join("generator.toml").is_file() {
            continue;
        }
        let kind = if is_dir { Some(Kind::Folder) } else { Kind::of(&path) };
        if let Some(kind) = kind {
            let shown = if kind == Kind::Folder { name } else { part_name(&path) };
            let count = if kind == Kind::Folder { parts_in(&path) } else { 0 };
            // A link's own time and length stay as they are when the part it points to is saved
            // again: the stamp is of the file the picture is drawn from.
            let linked = item.file_type().is_ok_and(|t| t.is_symlink());
            let meta = if linked { std::fs::metadata(&path).ok() } else { item.metadata().ok() };
            let modified = meta.as_ref().and_then(|m| m.modified().ok());
            let len = meta.as_ref().filter(|m| m.is_file()).map_or(0, std::fs::Metadata::len);
            out.push(Entry { path, name: shown, kind, count, modified, len });
        }
        if out.len() >= MAX_ENTRIES {
            break;
        }
    }
    out.sort_by(|a, b| (a.kind != Kind::Folder).cmp(&(b.kind != Kind::Folder)).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(out)
}

/// A part's name on its card: its file's name without the extension (`pin.step.gz` is "pin").
fn part_name(path: &Path) -> String {
    let path = path.to_string_lossy();
    let name = Path::new(solidcraft_engine::io::step_package::unpacked_name(&path));
    name.file_stem().map_or_else(String::new, |s| s.to_string_lossy().to_string())
}

/// `entries` in the library's sort order (#23334): folders first, then by name or by date
/// modified, ascending or descending as the preference says. Name order ignores case.
pub fn sorted(mut entries: Vec<Entry>, sort: LibrarySort) -> Vec<Entry> {
    entries.sort_by(|a, b| {
        let folders_first = (a.kind != Kind::Folder).cmp(&(b.kind != Kind::Folder));
        let order = match sort {
            LibrarySort::NameAscending | LibrarySort::NameDescending => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            LibrarySort::ModifiedDescending | LibrarySort::ModifiedAscending => a.modified.cmp(&b.modified),
        };
        let ascending = matches!(sort, LibrarySort::NameAscending | LibrarySort::ModifiedAscending);
        let mut key = if ascending { order } else { order.reverse() };
        // A folder's own name breaks its date tie, and equal keys keep a stable, name-sorted list.
        key = key.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        folders_first.then(key)
    });
    entries
}

/// How many folders deep a folder card's count looks, and how many folders it opens in all: a
/// library on a network drive or with a huge tree does not stall its listing.
const COUNT_DEPTH: usize = 6;
const COUNT_FOLDERS: usize = MAX_ENTRIES;

/// How many designs and parts a folder holds, the ones in its subfolders included (0 when it can't
/// be read). A folder that holds only subfolders says how many parts they hold, so the card is
/// worth opening (ticket 5546). Entries the listing leaves out (a leading `.` or `~`) are left out
/// here too, and a folder is told from a part by being a folder first (`assembly.step/` is a
/// folder, as in [`list`]). A folder is counted once even when links lead to it again, so a link
/// back up the tree adds nothing. A folder's own parts are counted before any subfolder is read, so
/// the number never falls below what the folder holds directly; in a tree so large that the limits
/// of depth and folders opened cut the walk short, the parts beyond them are not counted.
fn parts_in(dir: &Path) -> usize {
    fn walk(dir: &Path, depth: usize, reads: &mut usize, seen: &mut std::collections::HashSet<PathBuf>) -> usize {
        if dir.join("generator.toml").is_file() {
            return 0;
        }
        // The same folder reached again, through a link: its parts are already counted.
        if !seen.insert(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())) {
            return 0;
        }
        let Ok(read) = std::fs::read_dir(dir) else { return 0 };
        let (mut count, mut folders) = (0, Vec::new());
        for item in read.flatten().take(MAX_ENTRIES) {
            let name = item.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.starts_with('~') {
                continue;
            }
            let path = item.path();
            let is_dir = item.file_type().map(|t| if t.is_symlink() { path.is_dir() } else { t.is_dir() }).unwrap_or(false);
            if is_dir {
                folders.push(path);
            } else if Kind::of(&path).is_some() {
                count += 1;
            }
        }
        for folder in folders {
            if depth >= COUNT_DEPTH || *reads >= COUNT_FOLDERS {
                break;
            }
            *reads += 1;
            count += walk(&folder, depth + 1, reads, seen);
        }
        count
    }
    walk(dir, 0, &mut 0, &mut std::collections::HashSet::new())
}

fn root(app: &SolveApp) -> Option<PathBuf> {
    let f = app.preferences.library_folder.trim();
    (!f.is_empty()).then(|| PathBuf::from(f))
}

/// Show the library from `folder` (kept in the preferences).
pub fn set_folder(app: &mut SolveApp, folder: &str) {
    crate::prefs::remember_send_choice(app, |p| {
        folder.clone_into(&mut p.library_folder);
        p.library_subfolder.clear();
    });
    app.preferences.library_open = true;
    app.parts_library.current = None;
    app.parts_library.listed = None;
    app.parts_library.entries.clear();
    app.parts_library.error = None;
}

/// Ask for the folder with the host's dialog.
pub fn choose_folder(app: &mut SolveApp) {
    if app.services.pick_folder.is_none() {
        app.set_status(solidcraft_ui_text::tr_by_id("parts_library.no_picker").to_string(), true);
        return;
    }
    let current = app.preferences.library_folder.clone();
    app.pick_folder(&current, |app, path| {
        if let Some(p) = path {
            set_folder(app, &p);
        }
    });
}

/// The folder shown: the one browsed into, else the remembered subfolder, else the library folder.
/// Nothing here touches the disk (a share can be slow): a remembered subfolder that is gone shows
/// the library folder once its listing fails.
fn current(app: &SolveApp) -> Option<PathBuf> {
    app.parts_library.current.clone().or_else(|| {
        let root = root(app)?;
        let sub = app.preferences.library_subfolder.trim();
        let plain = Path::new(sub).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        Some(if !sub.is_empty() && plain { root.join(sub) } else { root })
    })
}

/// Browse into `dir` (the library folder or one inside it) and remember it.
fn enter(app: &mut SolveApp, ctx: &egui::Context, dir: PathBuf) {
    let sub = root(app).and_then(|r| dir.strip_prefix(&r).ok().map(|rel| rel.to_string_lossy().replace('\\', "/"))).unwrap_or_default();
    crate::prefs::remember_send_choice(app, |p| sub.clone_into(&mut p.library_subfolder));
    app.parts_library.current = Some(dir);
    app.parts_library.entries.clear();
    app.parts_library.error = None;
    refresh(app, ctx, true);
}

/// The folder is being read and nothing from it has come in yet.
fn reading(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.parts_library.listing.is_some() && app.parts_library.entries.is_empty()
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = app;
        false
    }
}

/// Read the shown folder again when it changed or the listing is old.
fn refresh(app: &mut SolveApp, ctx: &egui::Context, force: bool) {
    let Some(dir) = current(app) else { return };
    let now = crate::now_ms();
    let fresh = app.parts_library.listed.as_ref().is_some_and(|(d, at)| *d == dir && now - at < RESCAN_MS);
    if fresh && !force {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !force && app.parts_library.listing.is_some() && app.parts_library.listed.as_ref().is_some_and(|(d, _)| *d == dir) {
        return;
    }
    app.parts_library.listed = Some((dir.clone(), now));
    #[cfg(not(target_arch = "wasm32"))]
    {
        // A share can be slow: list it off the window thread.
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("library".into()).spawn(move || {
            let listing = list(&dir);
            let _ = tx.send((dir, listing));
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            app.parts_library.listing = Some(rx);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = ctx;
        take_listing(app, (dir.clone(), list(&dir)));
    }
}

fn take_listing(app: &mut SolveApp, (dir, listing): Listing) {
    if current(app).as_deref() != Some(dir.as_path()) {
        return;
    }
    match listing {
        Ok(entries) => {
            app.parts_library.error = None;
            app.parts_library.entries = entries;
        }
        Err(_) if app.parts_library.current.is_none() && !app.preferences.library_subfolder.is_empty() => {
            // The remembered subfolder is gone: the library folder instead.
            crate::prefs::remember_send_choice(app, |p| p.library_subfolder.clear());
            app.parts_library.listed = None;
        }
        Err(e) => {
            app.parts_library.error = Some(e);
            app.parts_library.entries.clear();
        }
    }
}

/// Per frame: listings and pictures that came in.
pub fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    // Escape over the library lets the selected card go. It is read here, at the start of the frame,
    // over where the card was drawn last frame: a handler drawn before the panel can consume the key.
    let last = app.parts_library.shown.take();
    let over = last.is_some_and(|rect| ctx.input(|i| i.pointer.latest_pos()).is_some_and(|at| rect.contains(at)));
    if app.parts_library.selected.is_some() && over && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.parts_library.selected = None;
    }
    if !app.preferences.library_open {
        return;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(rx) = &app.parts_library.listing
            && let Ok(l) = rx.try_recv()
        {
            app.parts_library.listing = None;
            take_listing(app, l);
        }
        let mut done = false;
        while let Some(rx) = &app.parts_library.pictures {
            match rx.try_recv() {
                Ok(drawn) => take_picture(&mut app.parts_library.thumbs, &app.parts_library.drawn, ctx, drawn),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if done {
            app.parts_library.pictures = None;
        }
        let (thumbs, stamps) = (&mut app.parts_library.thumbs, &app.parts_library.drawn);
        app.parts_library.slow_pictures.retain(|rx| {
            loop {
                match rx.try_recv() {
                    Ok(drawn) => take_picture(thumbs, stamps, ctx, drawn),
                    Err(std::sync::mpsc::TryRecvError::Empty) => break true,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break false,
                }
            }
        });
        start_pictures(&mut app.parts_library);
    }
    refresh(app, ctx, false);
}

#[cfg(not(target_arch = "wasm32"))]
fn start_pictures(l: &mut LibraryState) {
    if l.pictures.is_some() || l.queued.is_empty() {
        return;
    }
    // A big import can take minutes: it gets its own thread so the other cards don't wait on it.
    let (slow, keys): (Vec<String>, Vec<String>) =
        std::mem::take(&mut l.queued).into_iter().partition(|k| std::fs::metadata(k).is_ok_and(|m| m.len() > SLOW_PICTURE_BYTES));
    if !slow.is_empty() {
        // Held as blank until drawn, so a card doesn't queue it again.
        for key in &slow {
            l.thumbs.insert(key.clone(), None);
        }
        match spawn_pictures(l, slow.clone()) {
            Some(rx) => l.slow_pictures.push(rx),
            None => forget_pictures(l, &slow),
        }
    }
    if !keys.is_empty() {
        for key in &keys {
            l.thumbs.insert(key.clone(), None);
        }
        l.pictures = spawn_pictures(l, keys.clone());
        if l.pictures.is_none() {
            forget_pictures(l, &keys);
        }
    }
}

/// No thread could be started to draw `keys`: their blank placeholders go, so the cards ask
/// again.
#[cfg(not(target_arch = "wasm32"))]
fn forget_pictures(l: &mut LibraryState, keys: &[String]) {
    for key in keys {
        l.thumbs.remove(key);
        l.drawn.remove(key);
    }
}

#[cfg(not(target_arch = "wasm32"))]
const SLOW_PICTURE_BYTES: u64 = 16 * 1024 * 1024;

/// Show a picture that came in, unless its file was listed with another stamp since it was asked
/// for: that picture is of the file as it was, and the newer file is already queued.
#[cfg(not(target_arch = "wasm32"))]
fn take_picture(
    thumbs: &mut HashMap<String, Option<crate::ui_kit::PreviewTextures>>,
    drawn: &HashMap<String, Stamp>,
    ctx: &egui::Context,
    picture: Drawn,
) {
    let (key, stamp, img) = picture;
    if drawn.get(&key) == Some(&stamp) {
        crate::home::install_texture(thumbs, ctx, &key, img);
    }
}

/// Draw the pictures of `keys` on a thread of their own, each sent back with the stamp its file
/// had when it was asked for.
#[cfg(not(target_arch = "wasm32"))]
fn spawn_pictures(l: &LibraryState, keys: Vec<String>) -> Option<std::sync::mpsc::Receiver<Drawn>> {
    let keys: Vec<(String, Stamp)> = keys
        .into_iter()
        .map(|key| {
            let stamp = l.drawn.get(&key).copied().unwrap_or_default();
            (key, stamp)
        })
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = solidcraft_engine::kernel::kernel_thread("library pictures").spawn(move || {
        for (key, stamp) in keys {
            let img = std::panic::catch_unwind(|| crate::home::part_picture(&key)).ok().flatten();
            if tx.send((key, stamp, img)).is_err() {
                return;
            }
        }
    });
    spawned.is_ok().then_some(rx)
}

/// The picture of the part at `key`, whose file the listing found at `stamp`. One not drawn yet,
/// or drawn for the file as it was before it was written again, is queued to be drawn.
fn thumb(l: &mut LibraryState, key: &str, stamp: Stamp) -> Option<crate::ui_kit::PreviewArt> {
    if l.drawn.get(key).is_some_and(|asked| *asked != stamp) {
        l.thumbs.remove(key);
    }
    match l.thumbs.get(key) {
        Some(t) => t.as_ref().map(crate::ui_kit::PreviewTextures::art),
        None => {
            if !l.queued.iter().any(|k| k == key) {
                l.queued.push(key.to_string());
            }
            l.drawn.insert(key.to_string(), stamp);
            None
        }
    }
}

/// Where a part dropped at `pos` goes: the model point under it, else the ground plane there.
fn drop_point(app: &SolveApp, proj: &crate::viewport::Proj, pos: egui::Pos2) -> Vec3 {
    for h in crate::viewport::pick_3d(app, proj, pos) {
        if let crate::viewport::Hit::Face { point, .. } = h {
            return point;
        }
    }
    let (o, d) = proj.ray(pos);
    let up = if app.cam.up == solidcraft_viewport::UpAxis::Y { Vec3::Y } else { Vec3::Z };
    cad_values::Plane::from_normal(Vec3::ZERO, up)
        .and_then(|ground| ground.intersect_ray(o, d))
        .filter(|p| proj.to_screen(*p).is_some())
        .unwrap_or(Vec3::ZERO)
}

/// Put the part at `path` in the open design at `at` (mm): a card the user dragged or picked, so
/// a design on a server share is the user's choice and its server is allowed for the insert,
/// as Insert Design's file dialog allows it.
pub fn insert(app: &mut SolveApp, path: &Path, at: Vec3) -> Result<(), String> {
    if Kind::of(path) == Some(Kind::Design) {
        let mut request = crate::file_load::Request::new(&path.to_string_lossy(), crate::file_load::Kind::InsertDesign);
        request.picked = true;
        request.options.insert("translate".into(), json!([at.x, at.y, at.z]));
        request.options.insert("reuse".into(), json!(true));
        request.choose_configuration = true;
        request.tab = Some(app.docs.active_tab());
        let name = path.file_stem().map_or_else(String::new, |s| s.to_string_lossy().to_string());
        request.note = Some(tr!(app, "parts_library.inserted", name = &name));
        return crate::file_load::begin_request(app, request);
    }
    insert_now(app, path, at)
}

/// [`insert`] without waiting, for `ui.library`, whose folder the caller may have set: a share
/// needs the server allowed as any other path does.
fn insert_now(app: &mut SolveApp, path: &Path, at: Vec3) -> Result<(), String> {
    let p = path.to_string_lossy().to_string();
    match Kind::of(path) {
        Some(Kind::Design) => app.run("component.insert_design", json!({"path": p, "translate": [at.x, at.y, at.z], "reuse": true})).map(|_| ()),
        Some(Kind::Step | Kind::Mesh) => {
            app.insert_path_async(&p);
            Ok(())
        }
        _ => Err(tr!("parts_library.not_a_part", path = &p)),
    }
}

/// The view: a card dropped on it inserts its part there. Returns where it will land, for
/// [`paint_drop`] once the model is drawn.
pub fn view_drop(app: &mut SolveApp, ui: &egui::Ui, rect: egui::Rect, proj: &crate::viewport::Proj) -> Option<egui::Pos2> {
    let ctx = ui.ctx();
    if !egui::DragAndDrop::has_payload_of_type::<Dragged>(ctx) {
        return None;
    }
    // Over the view, not the panel lying over it: a card clicked, or let go where it was picked
    // up, inserts nothing.
    let over_panel = |p: &egui::Pos2| app.parts_library.shown.is_some_and(|r| r.contains(*p)) || crate::shell::covered(app, *p);
    let pos = ctx.pointer_hover_pos().filter(|p| rect.contains(*p) && !over_panel(p))?;
    let at = drop_point(app, proj, pos);
    if ctx.input(|i| i.pointer.primary_released())
        && let Some(d) = egui::DragAndDrop::take_payload::<Dragged>(ctx)
    {
        let deferred = Kind::of(&d.0) == Some(Kind::Design);
        match insert(app, &d.0, at) {
            Ok(()) if !deferred => say_inserted(app, &d.0),
            Ok(()) => {}
            Err(e) => app.set_status(e, true),
        }
    }
    proj.to_screen(at)
}

/// The status after a part is dropped on the view. The part's file name is shown as it is: the
/// status translator would rewrite a name that holds an English engine sentence.
fn say_inserted(app: &mut SolveApp, part: &Path) {
    let name = part_name(part);
    app.set_localized_status(tr!("parts_library.inserted", name = &name), false);
}

/// The mark where a dragged part will land.
pub fn paint_drop(painter: &egui::Painter, at: egui::Pos2) {
    painter.circle_stroke(at, Tokens::get().space_6, egui::Stroke::new(2.0, crate::workspace::tab_accent(&Tokens::get(), "MODEL").color));
}

/// While a part is dragged: its name in a chip by the pointer, so it is clear what will be
/// inserted. Tokens: the tooltip frame.
fn drag_chip(ui: &egui::Ui, e: &Entry) {
    let Some(at) = ui.ctx().pointer_interact_pos() else { return };
    let t = Tokens::get();
    let container = Container::new(ui.ctx(), Surface::Popup);
    container
        .area(egui::Id::unique("sc_library_drag"))
        .order(egui::Order::Tooltip)
        .fixed_pos(at + egui::vec2(t.space_14, t.space_10))
        .interactable(false)
        .show(ui.ctx(), |ui| {
            container.tooltip_frame(ui.ctx()).show(ui, |ui| {
                ui.label(egui::RichText::new(&e.name).color(t.form_ink).size(t.font_small));
            });
        });
}

/// What the card asked for this frame, done once it is drawn.
#[derive(Default)]
struct Acts {
    close: bool,
    refresh: bool,
    choose: bool,
    design_folder: bool,
    enter: Option<PathBuf>,
    open: Option<PathBuf>,
    insert: Option<PathBuf>,
    select: Option<PathBuf>,
}

/// The shared panel's body: the folder's breadcrumb with the size, the search (in the same row when
/// it fits), the cards and the hint.
/// The list scrolls inside the room the host gives it; the panel reports its natural height, so
/// a short folder makes a short panel.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    app.parts_library.shown = Some(ui.max_rect());
    let mut acts = Acts::default();
    let top = ui.cursor().top();
    let t = Tokens::get();
    let inset = egui::Margin::symmetric(t.space_12 as i8, t.space_6 as i8);
    let natural = egui::Frame::NONE.inner_margin(inset).show(ui, |ui| crate::ui_kit::catalog_scope(ui, |ui| contents(app, ui, &mut acts))).inner;
    crate::panel_runtime::report_content_extent(ui, top, natural + 2.0 * t.space_6, false);
    take(app, &ctx, acts);
}

/// The app bar's documents button (`|||`) is there: a desktop build with a folder picker, outside
/// the Start page.
pub(crate) fn available(app: &SolveApp) -> bool {
    !cfg!(target_arch = "wasm32") && app.services.pick_folder.is_some() && !app.home.open
}

/// Show or hide the panel, as the app bar's documents button and `view.parts_library` do.
pub(crate) fn toggle(app: &mut SolveApp) {
    app.preferences.library_open = !app.preferences.library_open;
}

/// The button's name, for its tooltip and the app bar's overflow menu.
pub(crate) fn toggle_label(app: &SolveApp) -> &'static str {
    if app.preferences.library_open { tr!("parts_library.hide") } else { tr!("parts_library.show") }
}

/// The app bar's documents button (`|||`): shows and hides the parts library. Returns whether it is
/// there; the shared bar renderer paints it from the response this leaves.
pub(crate) fn app_bar_toggle(app: &mut SolveApp, ui: &mut egui::Ui, rect: egui::Rect) -> bool {
    if !available(app) {
        return false;
    }
    let t = Tokens::get();
    let id = ui.scope_id().with("document_browser_toggle");
    let response = ui.interact(rect, id, egui::Sense::click());
    let label = toggle_label(app);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    crate::scenario::publish_handle("library:toggle", rect.center());
    crate::scenario::publish_rect("library:toggle", rect);
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 4.0, t.app_bar_hover);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(rect.shrink(1.0), 4.0, egui::Stroke::new(1.0, t.app_bar_text), egui::StrokeKind::Inside);
    }
    crate::icons::paint_app_bar(ui.painter(), rect.shrink(4.0), "document_browser", 1.0);
    if response.on_hover_text(label).clicked() {
        ui.memory_mut(|memory| memory.request_focus(id));
        toggle(app);
    }
    true
}

/// The ⋯ menu's row that opens the shown folder in the system's file manager (#44883).
pub(crate) const OPEN_FOLDER: &str = "open-folder";

/// Whether a library folder is chosen.
pub(crate) fn has_folder(app: &SolveApp) -> bool {
    root(app).is_some()
}

/// A header action of the shared panel, or a row of its ⋯ menu: read the folder again, choose another or the open
/// design's folder, or open the shown one in the file manager.
pub(crate) fn header_action(app: &mut SolveApp, id: &str) {
    match id {
        // The next tick reads it again.
        "refresh" => app.parts_library.listed = None,
        "choose-folder" => choose_folder(app),
        "design-folder" => {
            if let Some(dir) = app.session.path.as_deref().and_then(|p| Path::new(p).parent()).map(|d| d.to_string_lossy().to_string()) {
                set_folder(app, &dir);
            }
        }
        OPEN_FOLDER => {
            if let (Some(show), Some(dir)) = (&app.services.show_in_folder, current(app)) {
                show(&dir.to_string_lossy());
            }
        }
        _ => {}
    }
}

fn take(app: &mut SolveApp, ctx: &egui::Context, acts: Acts) {
    if acts.close {
        app.preferences.library_open = false;
    }
    if acts.refresh {
        refresh(app, ctx, true);
    }
    if acts.choose {
        choose_folder(app);
    }
    if acts.design_folder
        && let Some(dir) = app.session.path.as_deref().and_then(|p| Path::new(p).parent()).map(|d| d.to_string_lossy().to_string())
    {
        set_folder(app, &dir);
    }
    if let Some(p) = acts.select {
        // A second click on the selected card lets it go.
        app.parts_library.selected = if app.parts_library.selected.as_ref() == Some(&p) { None } else { Some(p) };
    }
    if let Some(dir) = acts.enter {
        enter(app, ctx, dir);
    }
    if let Some(p) = acts.insert
        && let Err(e) = insert(app, &p, Vec3::ZERO)
    {
        app.set_status(e, true);
    }
    if let Some(p) = acts.open {
        crate::home::open_recent(app, &p.to_string_lossy());
    }
}

/// The shown folder's entries the search leaves, in the library's sort order (#23334).
fn filtered(app: &SolveApp) -> Vec<Entry> {
    let filter = app.parts_library.filter.to_lowercase();
    let entries = app.parts_library.entries.iter().filter(|e| filter.is_empty() || e.name.to_lowercase().contains(&filter)).cloned().collect();
    sorted(entries, app.preferences.library_sort)
}

/// Returns the body's natural height: its fixed bands plus the whole list, however much of it
/// shows.
fn contents(app: &mut SolveApp, ui: &mut egui::Ui, acts: &mut Acts) -> f32 {
    let t = Tokens::get();
    let top = ui.cursor().top();
    let Some(root) = root(app) else {
        no_folder(app, ui, acts);
        footer(ui);
        return ui.cursor().top() - top;
    };
    let here = current(app).unwrap_or_else(|| root.clone());
    if !breadcrumb(app, ui, &root, &here, acts) {
        search(app, ui, acts);
    }
    let room = ui.available_height() - crate::ui_kit::catalog_footer_height(ui) - t.space_8;
    let list = egui::ScrollArea::vertical().id_salt("library_list").max_height(room.max(0.0)).auto_shrink([false, true]);
    // How much taller the whole list is than the part of it that shows.
    let mut hidden = 0.0;
    if let Some(error) = app.parts_library.error.clone() {
        unreadable(ui, &error, acts);
    } else if reading(app) {
        let out = list.show(ui, |ui| placeholders(app, ui));
        hidden = (out.content_size.y - out.inner_rect.height()).max(0.0);
    } else if app.parts_library.entries.is_empty() {
        state(ui, "folder", None, tr!("parts_library.empty"));
        if crate::ui_kit::button(ui, tr!("parts_library.choose_another"), crate::ui_kit::Button::Normal).clicked() {
            acts.choose = true;
        }
    } else {
        let entries = filtered(app);
        if entries.is_empty() {
            state(ui, "folder", Some(t.form_dim), tr!("parts_library.no_match"));
            let clear = crate::ui_kit::button(ui, tr!("parts_library.clear_search"), crate::ui_kit::Button::Normal);
            crate::scenario::publish_handle("library:clear_search", clear.rect.center());
            if clear.clicked() {
                app.parts_library.filter.clear();
            }
        } else {
            // Only the rows in sight are laid out, and only their pictures drawn.
            // The panel's outer size decides, not the body's room left after the header rows.
            let is_wide = match panel_outer(app) {
                Some(outer) => wide(outer.width(), outer.height()),
                None => wide(ui.available_width(), ui.available_height()),
            };
            let grid = card_size(app.preferences.library_size).map(|size| {
                if is_wide {
                    Grid::one_row(size, entries.len())
                } else {
                    Grid::new(size, ui.available_width() - SCROLL_BAR, ui.spacing().item_spacing.y)
                }
            });
            // The List size has no grid: in a wide panel its entries run across the same row.
            let list_row = is_wide && grid.is_none();
            app.parts_library.list_row = list_row;
            let row_layout = list_row || grid.is_some_and(|g| g.single_row);
            let now = ui.input(|i| i.time);
            // The cards slide between grids of columns only; a switch to or from the row just jumps.
            if let (Some(was), Some(grid)) = (app.parts_library.grid, grid)
                && !was.same_columns(&grid)
                && !was.single_row
                && !grid.single_row
            {
                app.parts_library.slide = Some((was, now));
            }
            app.parts_library.grid = grid;
            if app.parts_library.slide.is_some_and(|(_, at)| now - at >= SLIDE) || grid.is_none() || row_layout {
                app.parts_library.slide = None;
            }
            if row_layout {
                // The row takes a plain wheel sideways, as the ribbon's tabs do. Cards taller than the
                // room left under the search also scroll up and down, so they are never clipped.
                let tall = grid.map_or(t.control_height, |g| g.size.height()) > room;
                let out = ui
                    .scope(|ui| {
                        ui.style_mut().always_scroll_the_only_direction = true;
                        egui::ScrollArea::horizontal()
                            .scroll([true, tall])
                            .id_salt("library_row")
                            .max_height(room.max(0.0))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                if tall {
                                    crate::ui_kit::plain_wheel_sideways(ui);
                                }
                                list_view(app, ui, acts, &entries, 0..1)
                            })
                    })
                    .inner;
                hidden = (out.content_size.y - out.inner_rect.height()).max(0.0);
            } else {
                let columns = grid.map_or(1, |g| g.columns);
                let row = grid.map_or(t.control_height, |g| g.size.height());
                let out = list.show_rows(ui, row, entries.len().div_ceil(columns), |ui, rows| list_view(app, ui, acts, &entries, rows));
                hidden = (out.content_size.y - out.inner_rect.height()).max(0.0);
                if hidden - out.state.clamped_offset().y > 1.0 {
                    fade_out_below(ui, out.inner_rect, t.panel);
                }
            }
        }
    }
    footer(ui);
    ui.cursor().top() - top + hidden
}

/// The cards fade out at the list's foot while more of them lie below.
fn fade_out_below(ui: &egui::Ui, list: egui::Rect, panel: egui::Color32) {
    let height = Tokens::get().space_24.min(list.height() / 3.0);
    let band = egui::Rect::from_min_max(egui::pos2(list.left(), list.bottom() - height), list.max);
    let mut mesh = egui::Mesh::default();
    let clear = egui::Color32::TRANSPARENT;
    mesh.colored_vertex(band.left_top(), clear);
    mesh.colored_vertex(band.right_top(), clear);
    mesh.colored_vertex(band.right_bottom(), panel);
    mesh.colored_vertex(band.left_bottom(), panel);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// No folder chosen yet.
fn no_folder(app: &SolveApp, ui: &mut egui::Ui, acts: &mut Acts) {
    state(ui, "folder", None, tr!("parts_library.no_folder"));
    let b = crate::ui_kit::button(ui, tr!("parts_library.choose"), crate::ui_kit::Button::Primary);
    crate::scenario::publish_handle("library:choose", b.rect.center());
    if b.clicked() {
        acts.choose = true;
    }
    if crate::ui_kit::button(ui, tr!("parts_library.design_folder"), crate::ui_kit::Button::Enabled(app.session.path.is_some())).clicked() {
        acts.design_folder = true;
    }
}

/// A folder that can't be read: its message, Try again and another folder. The breadcrumb keeps
/// its path.
fn unreadable(ui: &mut egui::Ui, error: &str, acts: &mut Acts) {
    let t = Tokens::get();
    state(ui, "folder", Some(t.error), tr!("parts_library.unreadable"));
    ui.label(egui::RichText::new(error).size(t.font_small).color(t.text_dim));
    ui.horizontal(|ui| {
        if crate::ui_kit::button(ui, tr!("parts_library.try_again"), crate::ui_kit::Button::Primary).clicked() {
            acts.refresh = true;
        }
        if crate::ui_kit::button(ui, tr!("parts_library.choose_another"), crate::ui_kit::Button::Normal).clicked() {
            acts.choose = true;
        }
    });
}

/// A state's icon (in `ink`, else the accent) and its line of text.
fn state(ui: &mut egui::Ui, icon: &str, ink: Option<egui::Color32>, text: &str) {
    let t = Tokens::get();
    let side = t.space_24 + t.space_8;
    let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), side), egui::Sense::hover());
    let at = egui::Rect::from_center_size(r.center(), egui::vec2(side, side));
    crate::icons::paint_ink(ui.painter(), at, icon, ink.unwrap_or(crate::workspace::tab_accent(&t, "MODEL").color));
    ui.vertical_centered(|ui| ui.label(egui::RichText::new(text).size(t.font_small).color(t.form_ink)));
}

/// The shared panel header's status: the shown folder's item count, once a folder is chosen.
pub(crate) fn status(app: &SolveApp) -> Option<String> {
    root(app).map(|_| item_count(app))
}

/// The Sort by button's menu: the four card orders, the current one marked (#23334).
pub(crate) fn sort_items(app: &SolveApp) -> Vec<crate::ui_kit::Item> {
    let tr = solidcraft_ui_text::tr;
    LibrarySort::ALL
        .into_iter()
        .map(|sort| {
            let item = crate::ui_kit::Item::action("ui.librarySort", tr(sort.label_id()), "sort_by").with(json!({ "sort": sort.id() }));
            if app.preferences.library_sort == sort { item.key("current") } else { item }
        })
        .collect()
}

/// "N items" ("1 item"); while searching, those the search leaves.
fn item_count(app: &SolveApp) -> String {
    let n = if app.parts_library.filter.is_empty() { app.parts_library.entries.len() } else { filtered(app).len() };
    solidcraft_ui_text::format(if n == 1 { "parts_library.items_one" } else { "parts_library.items" }, &[("n", &n.to_string())])
}

/// The width kept for [`item_count`] beside the search field: that of any count up to the folder's,
/// so the field neither moves nor changes rows as the search leaves fewer.
fn item_count_room(app: &SolveApp, ui: &egui::Ui) -> f32 {
    let any = "0".repeat(app.parts_library.entries.len().to_string().len().max(2));
    small_text_width(ui, &solidcraft_ui_text::format("parts_library.items", &[("n", &any)]))
        .max(small_text_width(ui, &solidcraft_ui_text::format("parts_library.items_one", &[("n", "1")])))
}

fn small_text_width(ui: &egui::Ui, text: &str) -> f32 {
    let t = Tokens::get();
    ui.painter().layout_no_wrap(text.to_owned(), egui::FontId::proportional(t.font_small), t.text_dim).size().x
}

/// Up a level inside a subfolder, the folder button (another folder), the folder shown (cut short;
/// an ellipsis stands for the levels between, named in its tooltip), the card size button and the item
/// count on the right. The search field fills the space between when the row has room for it with
/// nothing cut short; returns whether it did.
fn breadcrumb(app: &mut SolveApp, ui: &mut egui::Ui, root: &Path, here: &Path, acts: &mut Acts) -> bool {
    let t = Tokens::get();
    let name = |p: &Path| p.file_name().map_or_else(|| p.to_string_lossy().to_string(), |n| n.to_string_lossy().to_string());
    let count = item_count(app);
    let levels: Vec<String> =
        here.strip_prefix(root).map(|r| r.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect()).unwrap_or_default();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = t.space_4;
        let counted =
            ui.painter().layout_no_wrap(count.clone(), egui::FontId::proportional(t.font_small), t.text_dim).size().x + t.space_24 + t.space_4;
        if here != root {
            let up = crate::ui_kit::compact_button(ui, crate::ui_kit::MOVE_UP, tr!("parts_library.up"), true, false)
                .on_hover_text(tr!("parts_library.up"));
            crate::scenario::publish_handle("library:up", up.rect.center());
            if up.clicked() {
                acts.enter = here.parent().map(Path::to_path_buf).filter(|p| p.starts_with(root)).or_else(|| Some(root.to_path_buf()));
            }
        }
        // Only the panel's width and what the row holds decide, never the last frame, so the layout
        // is steady at every width and changes once on the way across.
        let gap = ui.spacing().item_spacing.x;
        let mut path = crate::ui_kit::folder_button_width(ui, &name(root));
        if levels.len() > 1 {
            path += small_text_width(ui, "/") + small_text_width(ui, "…") + 2.0 * gap;
        }
        if let Some(last) = levels.last() {
            path += small_text_width(ui, "/") + small_text_width(ui, last) + 2.0 * gap;
        }
        // The search field's inset for its glyph, and its hint.
        let least = SEARCH_WIDTH.max(small_text_width(ui, tr!("parts_library.search")) + t.space_24 + t.space_8);
        let end = item_count_room(app, ui) + t.space_24 + gap + t.space_8;
        let beside = path + t.space_8 + least + end <= ui.available_width();
        let room = ui.available_width() - counted - t.space_8;
        let folder = crate::ui_kit::folder_button(
            ui,
            &name(root),
            if beside {
                f32::INFINITY
            } else if levels.is_empty() {
                room
            } else {
                room * 0.5
            },
            crate::workspace::tab_accent(&t, "MODEL"),
        )
        .on_hover_text(format!("{}\n{}", tr!("parts_library.choose_another"), root.to_string_lossy()));
        crate::scenario::publish_target("library:folder", folder.rect);
        if folder.clicked() {
            acts.choose = true;
        }
        let dim = |s: &str| egui::RichText::new(s).size(t.font_small).color(t.text_dim);
        if levels.len() > 1 {
            ui.label(dim("/"));
            ui.label(dim("…")).on_hover_text(levels[..levels.len() - 1].join("/"));
        }
        if let Some(last) = levels.last() {
            ui.label(dim("/"));
            let left = (ui.available_width() - counted - t.space_8).max(t.space_24);
            ui.scope(|ui| {
                ui.set_max_width(left);
                ui.add(egui::Label::new(egui::RichText::new(last).size(t.font_small).color(t.form_ink)).truncate());
            });
        }
        if beside {
            // Before the card size button, so Tab goes along the row.
            let rest = ui.available_rect_before_wrap();
            let field = egui::Rect::from_x_y_ranges(rest.left() - gap + t.space_8..=rest.right() - end, folder.rect.y_range());
            let row = egui::Layout::left_to_right(egui::Align::Center);
            ui.scope_builder(egui::UiBuilder::new().max_rect(field).layout(row), |ui| search(app, ui, acts));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (at, _) = ui.allocate_exact_size(egui::vec2(t.space_24, t.space_24), egui::Sense::hover());
            size_menu(app, ui, at);
            let count = ui.label(dim(&count));
            crate::scenario::publish_target("library:count", count.rect);
        });
        beside
    })
    .inner
}

/// The card size (Small, Medium, Large or List), out of the way in a menu at the row's end.
fn size_menu(app: &mut SolveApp, ui: &mut egui::Ui, at: egui::Rect) {
    let tr = solidcraft_ui_text::tr;
    // One icon for every size: the button's id includes its icon, so a size that changed the icon
    // would close the open menu on the pick.
    let menu = crate::ui_kit::filter_button_at(ui, at, "grid", tr("parts_library.card_size"), 0, |ui| {
        ui.set_width(CARD_WIDTH * 0.75);
        let mut size = LibrarySize::ALL.iter().position(|s| *s == app.preferences.library_size).unwrap_or(1);
        let labels: Vec<&str> = LibrarySize::ALL.iter().map(|s| tr(s.label_id())).collect();
        if crate::ui_kit::segmented(
            ui,
            &mut size,
            &labels,
            crate::ui_kit::Segments {
                targets: &["library:size_small", "library:size_medium", "library:size_large", "library:size_list"],
                compact: true,
                intrinsic: true,
                ..Default::default()
            },
        ) {
            crate::prefs::remember_send_choice(app, |p| p.library_size = LibrarySize::ALL[size]);
        }
    });
    crate::scenario::publish_handle("library:size", menu.response.rect.center());
}

/// The search field; one id wherever it is drawn, so the text and the focus outlast a change of
/// rows. Esc clears it, then closes the panel; Ctrl+F or `/` over the panel focuses it;
/// F5 reads the folder again.
fn search(app: &mut SolveApp, ui: &mut egui::Ui, acts: &mut Acts) {
    let id = egui::Id::unique("library_search");
    let r = crate::ui_kit::search_field(ui, id, &mut app.parts_library.filter, tr!("parts_library.search"));
    crate::scenario::publish_target("library:search", r.rect);
    let over = app.parts_library.shown.is_some_and(|c| ui.ctx().pointer_hover_pos().is_some_and(|p| c.contains(p)));
    let nothing_focused = ui.ctx().memory(|m| m.focused().is_none());
    if over && nothing_focused && ui.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::F)) || i.key_pressed(egui::Key::Slash)) {
        r.request_focus();
    }
    if nothing_focused && ui.input(|i| i.key_pressed(egui::Key::F5)) {
        acts.refresh = true;
    }
    if (r.has_focus() || r.lost_focus()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        // The search's own Esc: no tool or selection is cancelled with it.
        app.esc_handled = true;
        if app.parts_library.filter.is_empty() {
            acts.close = true;
        } else {
            app.parts_library.filter.clear();
            r.request_focus();
        }
    }
}

/// Cards at their final size while the folder is read.
fn placeholders(app: &SolveApp, ui: &mut egui::Ui) {
    let t = Tokens::get();
    let room = ui.available_width() - SCROLL_BAR;
    match card_size(app.preferences.library_size) {
        Some(size) => {
            let grid = Grid::new(size, room, ui.spacing().item_spacing.y);
            for row in 0..PLACEHOLDERS.div_ceil(grid.columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = PartCardSize::gap();
                    ui.add_space(grid.left);
                    for _ in 0..grid.columns.min(PLACEHOLDERS - row * grid.columns) {
                        crate::ui_kit::part_card(
                            ui,
                            PartCard {
                                name: "",
                                face: PartFace::Placeholder,
                                size,
                                width: grid.width,
                                selected: false,
                                dragging: false,
                                accent: crate::workspace::tab_accent(&t, "MODEL"),
                            },
                        );
                    }
                });
            }
        }
        None => {
            for _ in 0..PLACEHOLDERS {
                let (r, _) = ui.allocate_exact_size(egui::vec2(room, t.control_height), egui::Sense::hover());
                ui.painter().rect_filled(r.shrink2(egui::vec2(0.0, t.space_6)), t.radius_sm, t.dialog_footer);
            }
        }
    }
}

/// The `rows` of `entries` in sight: cards in the size's columns, or names.
fn list_view(app: &mut SolveApp, ui: &mut egui::Ui, acts: &mut Acts, entries: &[Entry], rows: std::ops::Range<usize>) {
    if app.parts_library.list_row {
        ui.horizontal(|ui| list_items(app, ui, acts, entries, rows));
    } else {
        list_items(app, ui, acts, entries, rows);
    }
}

fn list_items(app: &mut SolveApp, ui: &mut egui::Ui, acts: &mut Acts, entries: &[Entry], rows: std::ops::Range<usize>) {
    let t = Tokens::get();
    let grid = app.parts_library.grid;
    let list_row = app.parts_library.list_row;
    let dragging = egui::DragAndDrop::payload::<Dragged>(ui.ctx()).map(|d| d.0.clone());
    let columns = if list_row { entries.len().max(1) } else { grid.map_or(1, |g| g.columns) };
    let room = ui.available_width() - SCROLL_BAR;
    let accent = crate::workspace::tab_accent(&t, "MODEL");
    let slide = app.parts_library.slide.map(|(from, at)| (from, ((ui.input(|i| i.time) - at) / SLIDE) as f32));
    if slide.is_some() {
        ui.ctx().request_repaint();
    }
    for row in rows {
        let first = row * columns;
        let row = &entries[first..((row + 1) * columns).min(entries.len())];
        // A row of cards takes its full height in the list; each card is drawn at its place in
        // the centred grid, or on its way there while the columns change.
        let band = grid.map(|g| {
            let width = if g.single_row { g.span() } else { ui.available_width() };
            let (band, _) = ui.allocate_exact_size(egui::vec2(width, g.size.height()), egui::Sense::hover());
            egui::pos2(band.left(), band.top() - (first / g.columns) as f32 * g.row())
        });
        {
            for (k, e) in row.iter().enumerate() {
                // Cards scrolled out of the row's view are neither drawn nor their pictures loaded.
                if let (Some(g), Some(b)) = (grid, band)
                    && g.single_row
                    && dragging.as_ref() != Some(&e.path)
                {
                    let left = (b + g.at(first + k)).x;
                    let view = ui.clip_rect();
                    if left > view.right() || left + g.width < view.left() {
                        continue;
                    }
                }
                let badge = match e.kind {
                    Kind::Step => Some("STEP"),
                    Kind::Mesh => Some("MESH"),
                    _ => None,
                };
                let selected = app.parts_library.selected.as_ref() == Some(&e.path);
                let r = match grid {
                    Some(grid) => {
                        let size = grid.size;
                        let i = first + k;
                        let (offset, opacity) = match slide {
                            Some((from, p)) => slid(&from, &grid, i, p, room),
                            None => (grid.at(i), 1.0),
                        };
                        let place = egui::Rect::from_min_size(band.unwrap_or_default() + offset, egui::vec2(grid.width, size.height()));
                        let id = if e.count == 1 { "parts_library.folder_parts_one" } else { "parts_library.folder_parts" };
                        let parts = solidcraft_ui_text::format(id, &[("n", &e.count.to_string())]);
                        let face = if e.kind == Kind::Folder {
                            PartFace::Folder { count: &parts }
                        } else {
                            let key = e.path.to_string_lossy().to_string();
                            // main draws the picture again when the file is written anew (its stamp),
                            // and this branch shows the sizes a family comes in; a single file shows none.
                            PartFace::Part { picture: thumb(&mut app.parts_library, &key, e.stamp()), badge, sizes: None }
                        };
                        let dragging = dragging.as_ref() == Some(&e.path);
                        let mut card = ui.new_child(egui::UiBuilder::new().max_rect(place).id_salt(&e.path));
                        card.set_opacity(opacity);
                        crate::ui_kit::part_card(&mut card, PartCard { name: &e.name, face, size, width: grid.width, selected, dragging, accent })
                    }
                    None => {
                        let icon = match e.kind {
                            Kind::Folder => "folder",
                            Kind::Mesh => "mesh_body",
                            _ => "body",
                        };
                        if list_row {
                            // Each name gets its own cell, so one name's width does not cap the next.
                            ui.allocate_ui(egui::vec2(LIST_ENTRY_WIDTH, t.control_height), |ui| {
                                crate::ui_kit::part_row(ui, &e.name, icon, badge, selected, accent)
                            })
                            .inner
                        } else {
                            ui.set_width(room);
                            crate::ui_kit::part_row(ui, &e.name, icon, badge, selected, accent)
                        }
                    }
                };
                crate::scenario::publish_handle(&format!("library:{}", e.name), r.rect.center());
                if e.kind == Kind::Folder {
                    if r.clicked() {
                        acts.enter = Some(e.path.clone());
                    }
                    continue;
                }
                if r.clicked() {
                    acts.select = Some(e.path.clone());
                }
                // The card's own response carries the drag (an overlaid drag source took the
                // pointer from it: no right click, no double click, #4432): a primary drag carries
                // the part to the view, which inserts it where it is let go; a double click or the
                // menu's Open opens it as its own document (a STEP or mesh file too).
                if r.drag_started_by(egui::PointerButton::Primary) {
                    egui::DragAndDrop::set_payload(ui.ctx(), Dragged(e.path.clone()));
                }
                if r.dragged_by(egui::PointerButton::Primary) {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    drag_chip(ui, e);
                }
                if r.double_clicked() {
                    acts.open = Some(e.path.clone());
                }
                let insert = if e.kind == Kind::Design { tr!("parts_library.insert") } else { tr!("parts_library.import") };
                let mut insert_item = crate::ui_kit::Item::action("library:menu_insert", insert, "");
                insert_item.aliases.push("library:menu_insert".into());
                let mut open_item = crate::ui_kit::Item::action("library:menu_open", tr!("parts_library.open"), "");
                open_item.aliases.push("library:menu_open".into());
                if let Some(picked) = crate::ui_kit::Menu::context_items(&r, &[insert_item, open_item]) {
                    match picked.id.as_str() {
                        "library:menu_insert" => acts.insert = Some(e.path.clone()),
                        "library:menu_open" => acts.open = Some(e.path.clone()),
                        _ => {}
                    }
                }
            }
        }
    }
}

/// The kit's catalog footer: the hint's first sentence, the whole hint on hover.
fn footer(ui: &mut egui::Ui) {
    let top = ui.cursor().top();
    crate::ui_kit::catalog_footer_with_tip(ui, tr!("parts_library.hint_short"), tr!("parts_library.hint"));
    let band = egui::Rect::from_min_max(egui::pos2(ui.min_rect().left(), top), egui::pos2(ui.min_rect().right(), ui.cursor().top()));
    crate::scenario::publish_handle("library:footer", band.center());
}

/// Esc while the search has the focus is the search's own, whatever runs before the card this frame.
pub(crate) fn takes_esc(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.has_focus(egui::Id::unique("library_search"))) && ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

/// `ui.library`: show or hide the card (`open`), set its card `size`, its `folder`, browse into a
/// `subfolder` of it, or `insert` a listed part (`at` mm, default the origin). Returns the card's
/// state and what the shown folder lists.
pub fn control(app: &mut SolveApp, p: &serde_json::Value) -> Result<serde_json::Value, String> {
    if let Some(folder) = p.get("folder").and_then(serde_json::Value::as_str) {
        if !Path::new(folder).is_dir() {
            return Err(format!("{folder} is not a folder"));
        }
        set_folder(app, folder);
        let listing = list(Path::new(folder));
        take_listing(app, (PathBuf::from(folder), listing));
    }
    if let Some(b) = p.get("open").and_then(serde_json::Value::as_bool) {
        app.preferences.library_open = b;
    }
    if let Some(v) = p.get("size") {
        let size = v.as_str().and_then(LibrarySize::from_id).ok_or("`size` must be small, medium, large or list")?;
        crate::prefs::remember_send_choice(app, |p| p.library_size = size);
    }
    if let Some(v) = p.get("sort") {
        let sort = v
            .as_str()
            .and_then(LibrarySort::from_id)
            .ok_or("`sort` must be name_ascending, name_descending, modified_descending or modified_ascending")?;
        crate::prefs::remember_send_choice(app, |p| p.library_sort = sort);
    }
    if let Some(sub) = p.get("subfolder").and_then(serde_json::Value::as_str) {
        let root = root(app).ok_or("no library folder set")?;
        // Only names of folders inside it: no `..`, no absolute or drive paths.
        let plain = Path::new(sub).components().all(|c| matches!(c, std::path::Component::Normal(_)));
        let dir = root.join(sub);
        if !plain || !dir.is_dir() {
            return Err(format!("{sub} is not a folder in the library"));
        }
        let sub = sub.replace('\\', "/");
        crate::prefs::remember_send_choice(app, |p| sub.clone_into(&mut p.library_subfolder));
        app.parts_library.current = Some(dir.clone());
        take_listing(app, (dir.clone(), list(&dir)));
    }
    if let Some(name) = p.get("insert").and_then(serde_json::Value::as_str) {
        // A part's file name picks it alone; its name, which a design and a STEP file can share
        // (`Bracket.solidcraft`, `Bracket.step`), picks it only when no other part has it.
        let parts = || app.parts_library.entries.iter().filter(|e| e.kind != Kind::Folder);
        let file_name = |e: &Entry| e.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let named: Vec<&Entry> = parts().filter(|e| e.name == name).collect();
        let e = match (parts().find(|e| file_name(e) == name), named.as_slice()) {
            (Some(e), _) => e.clone(),
            (None, [e]) => (*e).clone(),
            (None, []) => return Err(format!("no part `{name}` in the shown folder")),
            (None, several) => {
                let files: Vec<String> = several.iter().map(|e| file_name(e)).collect();
                return Err(format!("several parts in the shown folder are named `{name}` ({}): give the file name", files.join(", ")));
            }
        };
        let at = p
            .get("at")
            .and_then(|v| v.as_array())
            .map(|a| {
                Vec3::new(
                    a.first().and_then(serde_json::Value::as_f64).unwrap_or(0.0),
                    a.get(1).and_then(serde_json::Value::as_f64).unwrap_or(0.0),
                    a.get(2).and_then(serde_json::Value::as_f64).unwrap_or(0.0),
                )
            })
            .unwrap_or(Vec3::ZERO);
        insert_now(app, &e.path, at)?;
    }
    let kind = |k: Kind| match k {
        Kind::Folder => "folder",
        Kind::Design => "design",
        Kind::Step => "step",
        Kind::Mesh => "mesh",
    };
    Ok(json!({
        "open": app.preferences.library_open,
        "size": app.preferences.library_size.id(),
        "sort": app.preferences.library_sort.id(),
        "folder": app.preferences.library_folder,
        "shown": current(app).map(|p| p.to_string_lossy().to_string()),
        "entries": app.parts_library.entries.iter().map(|e| json!({"name": e.name, "kind": kind(e.kind), "path": e.path.to_string_lossy()})).collect::<Vec<_>>(),
        "error": app.parts_library.error,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprutcam_drawings_are_mesh_parts() {
        assert_eq!(Kind::of(Path::new("Quill.OSD")), Some(Kind::Mesh));
    }

    /// A folder of parts: two designs, a STEP file, a subfolder, and files the library leaves out.
    fn parts(dir: &Path) {
        let mut s = solidcraft_engine::Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("file.save", &json!({"path": dir.join("bracket.solidcraft")})).unwrap();
        s.execute("file.export", &json!({"path": dir.join("adapter.step")})).unwrap();
        let mut b = solidcraft_engine::Session::default();
        b.execute("solid.cylinder", &json!({"radius": 3, "height": 12})).unwrap();
        std::fs::create_dir_all(dir.join("Fasteners")).unwrap();
        b.execute("file.save", &json!({"path": dir.join("Fasteners").join("pin.solidcraft")})).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a part").unwrap();
        std::fs::write(dir.join(".hidden.step"), "x").unwrap();
    }

    /// A folder card counts the designs and parts in its subfolders too, so a folder that holds only
    /// subfolders does not say 0 (ticket 5546); hidden files and other files are not counted.
    #[test]
    fn a_folder_card_counts_the_parts_in_its_subfolders() {
        let h = crate::scenario::Harness::new();
        let deep = h.dir.join("part").join("dir1").join("dir2");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(h.dir.join("part").join("dir1").join("sp.step"), "x").unwrap();
        std::fs::write(h.dir.join("part").join("dir1").join("sp2.stl"), "x").unwrap();
        std::fs::write(h.dir.join("part").join("dir1").join("sp3.step.gz"), "x").unwrap();
        std::fs::write(deep.join("deep.stpZ"), "x").unwrap();
        std::fs::write(deep.join("notes.txt"), "x").unwrap();
        std::fs::write(deep.join("notes.gz"), "x").unwrap();
        std::fs::write(deep.join(".hidden.step"), "x").unwrap();
        let entries = list(&h.dir).unwrap();
        let part = entries.iter().find(|e| e.name == "part").unwrap();
        assert_eq!(part.count, 4, "the folder holds only a subfolder, which holds four parts in all");
        let inner = list(&h.dir.join("part")).unwrap();
        assert_eq!(inner[0].count, 4, "dir1 counts its own three and the one in dir2");
        let deepest = list(&h.dir.join("part").join("dir1")).unwrap();
        let shown: Vec<&str> = deepest.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(shown, ["dir2", "sp", "sp2", "sp3"], "a packed STEP file is named as the file inside it");
        assert_eq!(deepest.iter().find(|e| e.name == "dir2").unwrap().count, 1);
    }

    /// Every mesh format opened as one is a part, whatever its case; a scan is not.
    #[test]
    fn every_mesh_format_is_a_part() {
        for name in ["a.stl", "a.3mf", "a.obj", "a.GLB", "a.gltf", "a.usdz"] {
            assert_eq!(Kind::of(Path::new(name)), Some(Kind::Mesh), "{name}");
        }
        assert_eq!(Kind::of(Path::new("scan.ply")), None);
    }

    /// The count leaves out what the listing leaves out, treats `assembly.step/` as a folder, and
    /// counts a folder once even when a link leads back to it.
    #[test]
    fn a_folder_card_count_follows_the_listing_rules() {
        let h = crate::scenario::Harness::new();
        let top = h.dir.join("top");
        std::fs::create_dir_all(top.join("~cache")).unwrap();
        std::fs::write(top.join("~cache").join("a.step"), "x").unwrap();
        std::fs::create_dir_all(top.join("assembly.step")).unwrap();
        std::fs::write(top.join("assembly.step").join("one.step"), "x").unwrap();
        std::fs::write(top.join("assembly.step").join("two.step"), "x").unwrap();
        std::fs::write(top.join("own.step"), "x").unwrap();
        assert_eq!(parts_in(&top), 3, "own, and the two inside the folder named like a part; not the ~cache one");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&top, top.join("back")).unwrap();
            assert_eq!(parts_in(&top), 3, "a link back to the folder adds nothing");
        }
    }

    #[test]
    fn generator_packages_and_their_contents_are_not_static_parts() {
        let h = crate::scenario::Harness::new();
        let package = h.dir.join("Catalog parts/Generators/tiny");
        std::fs::create_dir_all(package.join("nested")).unwrap();
        std::fs::write(package.join("generator.toml"), "format = \"solidcraft-generator/2\"").unwrap();
        std::fs::write(package.join("tiny.sc"), "model").unwrap();
        std::fs::write(package.join("nested/other.sc"), "model").unwrap();
        assert!(list(package.parent().unwrap()).unwrap().is_empty());
        assert!(list(&package).unwrap().is_empty());
        assert!(list(&package.join("nested")).unwrap().is_empty());
        assert_eq!(parts_in(&h.dir), 0);
    }

    #[test]
    fn a_folder_lists_its_subfolders_then_its_designs_and_parts() {
        let h = crate::scenario::Harness::new();
        parts(&h.dir);
        let entries = list(&h.dir).unwrap();
        let named: Vec<(&str, Kind)> = entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
        assert_eq!(named.first(), Some(&("Fasteners", Kind::Folder)), "{named:?}");
        assert_eq!(entries[0].count, 1, "the folder card says how many parts it holds");
        assert!(named.contains(&("bracket", Kind::Design)) && named.contains(&("adapter", Kind::Step)), "{named:?}");
        assert!(!named.iter().any(|(n, _)| n.contains("notes") || n.contains("hidden")), "{named:?}");
        assert!(list(&h.dir.join("missing")).is_err());
    }

    /// The cards' order follows the sort preference (#23334): folders first in every order, then
    /// name A–Z, name Z–A, date modified newest first or oldest first. Equal keys fall back to
    /// name order, so the list is stable.
    #[test]
    fn the_sort_orders_the_cards_by_name_or_date_modified() {
        let at = |days: u64| Some(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(days * 86_400));
        let entry =
            |name: &str, kind: Kind, days: u64| Entry { path: PathBuf::from(name), name: name.into(), kind, count: 0, modified: at(days), len: 0 };
        let (folder, old, mid, new) = (
            entry("Fasteners", Kind::Folder, 10),
            entry("bracket", Kind::Design, 1),
            entry("adapter", Kind::Step, 5),
            entry("Bolt", Kind::Design, 9),
        );
        let source = vec![old.clone(), new.clone(), folder.clone(), mid.clone()];
        fn named(entries: &[Entry]) -> Vec<&str> {
            entries.iter().map(|e| e.name.as_str()).collect()
        }
        // The listing keeps name order with the folders first (the default).
        assert_eq!(named(&sorted(source.clone(), LibrarySort::NameAscending)), ["Fasteners", "adapter", "Bolt", "bracket"]);
        // Reversed names, still folders first.
        assert_eq!(named(&sorted(source.clone(), LibrarySort::NameDescending)), ["Fasteners", "bracket", "Bolt", "adapter"]);
        // Newest first: the newest file leads the files, the folder keeps its place.
        assert_eq!(named(&sorted(source.clone(), LibrarySort::ModifiedDescending)), ["Fasteners", "Bolt", "adapter", "bracket"]);
        // Oldest first.
        assert_eq!(named(&sorted(source.clone(), LibrarySort::ModifiedAscending)), ["Fasteners", "bracket", "adapter", "Bolt"]);
        // A file without a readable date sorts by name at the end of its date group.
        let mut no_date = entry("zebra", Kind::Design, 0);
        no_date.modified = None;
        let entries = sorted(vec![new.clone(), no_date.clone(), old.clone()], LibrarySort::ModifiedDescending);
        assert_eq!(named(&entries), ["Bolt", "bracket", "zebra"], "{entries:?}");
    }

    /// A card's picture is of its file as the listing found it (modification time and length): a
    /// part written again, such as one whose picture failed while it was still being copied in, is
    /// drawn again, and a picture of the file as it was before is not shown in its place.
    #[test]
    fn a_part_file_written_again_has_its_picture_drawn_again() {
        let h = crate::scenario::Harness::new();
        let path = h.dir.join("adapter.step");
        std::fs::write(&path, "ISO-10303-21; half").unwrap();
        let listed = |dir: &Path| list(dir).unwrap().into_iter().find(|e| e.name == "adapter").unwrap();
        let before = listed(&h.dir);
        let key = path.to_string_lossy().to_string();
        let mut l = LibraryState::default();
        assert!(thumb(&mut l, &key, before.stamp()).is_none());
        assert_eq!(l.queued, std::slice::from_ref(&key), "a new card asks for its picture");
        // The picture was drawn and could not be made: the file was not whole yet.
        l.queued.clear();
        l.thumbs.insert(key.clone(), None);
        assert!(thumb(&mut l, &key, before.stamp()).is_none());
        assert!(l.queued.is_empty(), "an unchanged file is not drawn again");
        std::fs::write(&path, "ISO-10303-21; the whole file, written again").unwrap();
        let after = listed(&h.dir);
        assert_ne!(after.stamp(), before.stamp(), "the listing sees the file written again");
        assert!(thumb(&mut l, &key, after.stamp()).is_none());
        assert_eq!(l.queued, std::slice::from_ref(&key), "the file written again is drawn again");
        // A picture of the file as it was, still on its way back, is not shown.
        take_picture(&mut l.thumbs, &l.drawn, &egui::Context::default(), (key.clone(), before.stamp(), None));
        assert!(!l.thumbs.contains_key(&key), "the old file's picture is dropped");
        take_picture(&mut l.thumbs, &l.drawn, &egui::Context::default(), (key.clone(), after.stamp(), None));
        assert!(l.thumbs.contains_key(&key), "the new file's picture is taken");
    }

    /// A card of a link is stamped from the file the link points to, which its picture is drawn
    /// from: saving that file again draws the picture again.
    #[cfg(any(windows, unix))]
    #[test]
    fn a_linked_part_is_stamped_from_the_file_it_points_to() {
        let h = crate::scenario::Harness::new();
        let (shelf, parts) = (h.dir.join("shelf"), h.dir.join("parts"));
        std::fs::create_dir_all(&shelf).unwrap();
        std::fs::create_dir_all(&parts).unwrap();
        let target = shelf.join("adapter.step");
        std::fs::write(&target, "ISO-10303-21; half").unwrap();
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&target, parts.join("adapter.step"));
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&target, parts.join("adapter.step"));
        // Making links may need rights this account lacks (Windows without Developer Mode).
        if made.is_err() {
            return;
        }
        let listed = || list(&parts).unwrap().remove(0);
        let before = listed();
        assert_eq!(before.len, 18, "the length of the file, not of the link");
        std::fs::write(&target, "ISO-10303-21; the whole file, written again").unwrap();
        assert_ne!(listed().stamp(), before.stamp(), "the listing sees the file written again");
    }

    /// Pictures no thread could be started for are asked for again.
    #[test]
    fn pictures_no_thread_was_started_for_are_asked_for_again() {
        let mut l = LibraryState::default();
        let key = "adapter.step".to_string();
        assert!(thumb(&mut l, &key, (None, 1)).is_none());
        l.queued.clear();
        l.thumbs.insert(key.clone(), None);
        forget_pictures(&mut l, std::slice::from_ref(&key));
        assert!(thumb(&mut l, &key, (None, 1)).is_none());
        assert_eq!(l.queued, std::slice::from_ref(&key));
    }

    /// The header's Sort by button opens the four orders, the current one marked; picking one
    /// reorders the cards and the choice is remembered with the preferences (#23334).
    #[test]
    fn the_sort_button_orders_the_cards_and_the_choice_is_kept() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        // The fixture writes bracket and adapter back to back, often within one clock tick, so
        // the test sets their dates: adapter is 100 s newer than bracket.
        let dated = |name: &str, secs: u64| {
            let file = std::fs::File::options().write(true).open(h.dir.join(name)).unwrap();
            file.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
        };
        dated("bracket.solidcraft", 1_700_000_000);
        dated("adapter.step", 1_700_000_100);
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(3);
        use crate::context_menu::{Target, items, run_item};
        use crate::panel_runtime::{HostControlTarget, HostPointerTarget};
        use solidcraft_engine::panels::{ControlId, InstanceId};
        h.app.home.open = false;
        h.frames(3);
        let button = HostControlTarget::Pointer(HostPointerTarget::HeaderAction {
            instance: InstanceId("parts-library".into()),
            action: ControlId("sort".into()),
        });
        let frame = h.app.universal_panel_frame().unwrap();
        let bounds = frame
            .controls
            .iter()
            .find(|c| c.target == button)
            .map(|c| crate::panel_runtime::egui_rect(c.bounds))
            .expect("the library header has the Sort by button");
        let at = bounds.center();
        h.call("ui.click", json!({"x": at.x, "y": at.y}));
        h.frames(3);
        assert_eq!(h.app.menu.target, Target::PartsLibrarySort, "the Sort by button opens the orders");
        assert!(
            crate::context_menu::open_from(&h.app, bounds, &Target::PartsLibrarySort),
            "the menu belongs to the button, so a second click closes it"
        );
        // The default is marked, and the menu offers all four orders.
        let all = items(&h.app, &Target::PartsLibrarySort);
        assert_eq!(all.len(), 4, "{all:?}");
        assert_eq!(all[0].shortcut, "current", "name A–Z starts marked: {all:?}");
        let pick = |h: &mut crate::scenario::Harness, sort: &str| {
            let item = items(&h.app, &Target::PartsLibrarySort)
                .into_iter()
                .find(|i| i.params.as_ref().is_some_and(|p| p["sort"] == sort))
                .unwrap_or_else(|| panic!("the menu offers the order {sort}"));
            run_item(&mut h.app, &item, egui::Pos2::ZERO);
        };
        pick(&mut h, "modified_descending");
        assert_eq!(h.app.preferences.library_sort, LibrarySort::ModifiedDescending);
        assert!(h.app.prefs().contains("library_sort"), "the order is kept with the preferences");
        // The cards take the preference's order (adapter's date was set 100 s after bracket's
        // above, so the order does not depend on the write clock), while the raw listing stays
        // in name order.
        let files = |h: &crate::scenario::Harness| {
            h.app.parts_library.entries.iter().filter(|e| e.kind != Kind::Folder).map(|e| e.name.clone()).collect::<Vec<_>>()
        };
        let shown = sorted(h.app.parts_library.entries.clone(), h.app.preferences.library_sort);
        let shown: Vec<_> = shown.iter().filter(|e| e.kind != Kind::Folder).map(|e| e.name.clone()).collect();
        assert_eq!(shown, ["adapter", "bracket"], "newest first: {shown:?}");
        assert_eq!(files(&h), ["adapter", "bracket"], "the listing itself is name order: name A–Z was never the mtime order's promise");
        pick(&mut h, "modified_ascending");
        assert_eq!(h.app.preferences.library_sort, LibrarySort::ModifiedAscending);
        let shown = sorted(h.app.parts_library.entries.clone(), h.app.preferences.library_sort);
        let shown: Vec<_> = shown.iter().filter(|e| e.kind != Kind::Folder).map(|e| e.name.clone()).collect();
        assert_eq!(shown, ["bracket", "adapter"], "oldest first: {shown:?}");
        assert!(control(&mut h.app, &json!({"sort": "name_ascending"})).is_ok());
        assert_eq!(h.app.preferences.library_sort, LibrarySort::NameAscending);
        assert!(control(&mut h.app, &json!({"sort": "newest"})).is_err(), "an unknown order is refused");
        assert_eq!(control(&mut h.app, &json!({})).unwrap()["sort"], "name_ascending", "the state names the order");
    }

    /// The card through `ui.library`: a folder chosen, shown, browsed into (and the subfolder
    /// remembered), a part inserted where asked as a linked component, the size changed; hidden
    /// again. The folder stays in the preferences.
    #[test]
    fn the_library_lists_a_folder_and_inserts_its_parts() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let dir = h.dir.to_string_lossy().to_string();
        let r = control(&mut h.app, &json!({"folder": dir})).unwrap();
        assert_eq!(r["open"], true);
        assert!(r["entries"].as_array().unwrap().iter().any(|e| e["name"] == "bracket" && e["kind"] == "design"), "{r}");
        h.frames(3);
        assert!(h.app.parts_library.shown.is_some(), "the card shows");
        assert!(h.app.prefs().contains("library_folder"), "the folder is kept with the preferences");
        control(&mut h.app, &json!({"insert": "bracket", "at": [50, 0, 0]})).unwrap();
        let links = h.app.session.execute("component.links", &json!({})).unwrap();
        assert_eq!(links["links"][0]["name"], "bracket", "{links}");
        let b = solidcraft_engine::view::bounds(&h.app.session).unwrap();
        assert!((b.min.x - 50.0).abs() < 1e-6, "placed where asked: {b:?}");
        let sub = control(&mut h.app, &json!({"subfolder": "Fasteners"})).unwrap();
        assert_eq!(sub["entries"][0]["name"], "pin", "{sub}");
        assert_eq!(h.app.preferences.library_subfolder, "Fasteners", "the subfolder is remembered");
        assert!(control(&mut h.app, &json!({"subfolder": ".."})).is_err(), "never above the library folder");
        assert!(control(&mut h.app, &json!({"insert": "nope"})).is_err());
        assert_eq!(control(&mut h.app, &json!({"size": "list"})).unwrap()["size"], "list");
        assert!(control(&mut h.app, &json!({"size": "huge"})).is_err());
        control(&mut h.app, &json!({"open": false})).unwrap();
        h.frames(2);
        assert!(h.app.parts_library.shown.is_none(), "hidden");
        assert!(control(&mut h.app, &json!({"folder": h.dir.join("bracket.solidcraft").to_string_lossy()})).is_err(), "a file is not a folder");
    }

    /// A design and a STEP file of one name (`Bracket.solidcraft`, `Bracket.step`) list as two
    /// parts named `Bracket`. Inserting `Bracket` is refused with both file names, instead of
    /// inserting whichever the folder listed first; each file name inserts that file.
    #[test]
    fn the_library_inserts_a_part_by_its_file_name_when_two_share_a_name() {
        let mut h = crate::scenario::Harness::new();
        let mut s = solidcraft_engine::Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 20, "height": 30})).unwrap();
        s.execute("file.save", &json!({"path": h.dir.join("Bracket.solidcraft")})).unwrap();
        let mut c = solidcraft_engine::Session::default();
        c.execute("solid.cylinder", &json!({"radius": 3, "height": 12})).unwrap();
        c.execute("file.export", &json!({"path": h.dir.join("Bracket.step")})).unwrap();
        let r = control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        assert_eq!(r["entries"].as_array().unwrap().iter().filter(|e| e["name"] == "Bracket").count(), 2, "{r}");
        let why = control(&mut h.app, &json!({"insert": "Bracket"})).expect_err("two parts are named Bracket");
        assert!(why.contains("Bracket.solidcraft") && why.contains("Bracket.step"), "{why}");
        assert!(h.app.session.model.state().bodies.is_empty(), "nothing inserted");
        control(&mut h.app, &json!({"insert": "Bracket.step"})).unwrap();
        let links = h.app.session.execute("component.links", &json!({})).unwrap();
        assert!(links["links"].as_array().is_none_or(Vec::is_empty), "the STEP file is imported, not the design linked: {links}");
        control(&mut h.app, &json!({"insert": "Bracket.solidcraft", "at": [50, 0, 0]})).unwrap();
        let links = h.app.session.execute("component.links", &json!({})).unwrap();
        assert_eq!(links["links"][0]["name"], "Bracket", "{links}");
    }

    /// A card's insertion chooses a saved row while keeping its drop position and reused
    /// definition. The control route inserts the file's saved state directly.
    #[test]
    fn insert_design_configuration_library_choice_keeps_placement_and_control_stays_nonmodal() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "en".into();
        let path = h.dir.join("family.sc");
        let mut source = solidcraft_engine::Session::default();
        for (command, params) in [
            ("parameters.add", json!({"name": "L", "expression": "25 mm"})),
            ("solid.box", json!({"length": "L", "width": 10, "height": 10})),
            ("config.configure", json!({"params": ["L"]})),
            ("config.row", json!({"name": "Default", "rename": "Short"})),
            ("config.row", json!({"name": "Long", "values": {"L": "30 mm"}})),
            ("config.activate", json!({"row": "Short"})),
            ("file.save", json!({"path": path})),
        ] {
            source.execute(command, &params).unwrap();
        }
        let long = source.doc.configs.rows.iter().find(|row| row.name == "Long").unwrap().id;
        let saved = std::fs::read(&path).unwrap();
        let inserted = tr!(h.app, "parts_library.inserted", name = "family");
        for x in [50.0, 100.0] {
            h.app.status = None;
            insert(&mut h.app, &path, Vec3::new(x, 0.0, 0.0)).unwrap();
            h.settle();
            assert!(h.app.insert_design_options.is_some(), "an interactive insertion offers the saved rows");
            assert!(h.app.status.as_ref().is_none_or(|status| status.0 != inserted), "choosing a row has not inserted anything yet");
            h.step(&json!({"click": {"handle": "insert_design:configuration"}})).unwrap();
            h.step(&json!({"widget": "Long"})).unwrap();
            h.step(&json!({"click": {"handle": "insert_design:ok"}})).unwrap();
            h.settle();
            assert_eq!(h.app.status.as_ref().map(|status| status.0.as_str()), Some(inserted.as_str()), "success is reported after insertion");
        }
        assert_eq!(h.app.session.doc.links.len(), 1, "the same row reuses its definition");
        let link = h.app.session.doc.links.values().next().unwrap();
        assert_eq!(link.configuration, Some(long));
        assert_eq!(link.configuration_identity, source.doc.configs.row_identity(long));
        assert_eq!(h.app.session.doc.occurrences.len(), 2);
        let bounds = solidcraft_engine::view::bounds(&h.app.session).unwrap();
        assert!((bounds.min.x - 50.0).abs() < 1e-6 && (bounds.max.x - 130.0).abs() < 1e-6, "each drop keeps its position: {bounds:?}");
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.links.is_empty());

        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        control(&mut h.app, &json!({"insert": "family", "at": [75, 0, 0]})).unwrap();
        assert!(h.app.insert_design_options.is_none(), "ui.library never opens a question");
        assert_eq!(h.app.session.doc.links.values().next().unwrap().configuration, None);
        assert_eq!(std::fs::read(&path).unwrap(), saved, "the picker leaves the source untouched");
    }

    /// A part dropped on the view says which part went in. A file named like an English engine
    /// sentence (the stem ends in its full stop) keeps its name in German.
    #[cfg(unix)]
    #[test]
    fn german_insert_status_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence, "the sample is a known engine sentence");
        say_inserted(&mut h.app, &h.dir.join(format!("{sentence}.step")));
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert_eq!(status, tr!("parts_library.inserted", name = sentence));
        assert!(!status.contains(&stitch), "{status}");
    }

    /// Frames until a file being opened has opened (or a minute has passed).
    fn opened(h: &mut crate::scenario::Harness) -> Option<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        h.frames(2);
        while h.app.file_load.busy() && std::time::Instant::now() < deadline {
            h.frames(1);
        }
        h.frames(2);
        h.app.session.path.clone()
    }

    /// A double click on a card opens its part as its own document, and a right click offers
    /// Insert and Open: the card's own response carries the drag, so nothing takes the pointer
    /// from it (an overlaid drag source did, and neither worked).
    #[test]
    fn a_double_click_or_the_right_click_menu_opens_a_part_on_its_own() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        // Past the cards' slide to their places, so the click lands on the card it aims at.
        h.frames(30);
        let at = crate::scenario::handle_at("library:bracket").expect("the bracket's card");
        h.step(&json!({"click": [at.x, at.y], "double": true})).unwrap();
        let path = opened(&mut h).expect("a double click opens it");
        assert!(path.ends_with("bracket.solidcraft"), "{path}");
        assert_eq!(h.app.session.execute("component.links", &json!({})).unwrap()["links"].as_array().map_or(0, Vec::len), 0, "opened, not inserted");

        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        // Past the cards' slide to their places, so the click lands on the card it aims at.
        h.frames(30);
        let at = crate::scenario::handle_at("library:adapter").expect("the STEP file's card");
        h.step(&json!({"click": [at.x, at.y], "button": "right"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("library:menu_insert").is_some(), "the right click shows the menu");
        let open = crate::scenario::handle_at("library:menu_open").expect("its Open");
        h.step(&json!({"click": [open.x, open.y]})).unwrap();
        // A STEP file asks its import options first: the defaults. The window opens once the
        // load reaches it.
        for _ in 0..600 {
            if crate::scenario::handle_at("import_options:ok").is_some() {
                break;
            }
            h.frames(1);
        }
        h.step(&json!({"click": {"handle": "import_options:ok"}})).unwrap();
        // A STEP file opens as a new design holding it as a component named after it.
        opened(&mut h);
        let occurrences = h.app.session.execute("inspect.measure", &json!({})).unwrap();
        let named = serde_json::to_string(&occurrences).unwrap_or_default().to_lowercase();
        assert!(named.contains("adapter") && !h.app.session.world_state().unwrap().bodies.is_empty(), "Open opened the STEP file: {occurrences}");
    }

    /// The size sets the columns: three Small, two Medium, one Large across; List is one name per
    /// row. Its segment picks it.
    #[test]
    fn the_size_lays_the_cards_out_in_its_columns() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(3);
        // Folders first: Fasteners, then adapter and bracket.
        let at = |h: &mut crate::scenario::Harness, size: LibrarySize| {
            // The sizes sit in the card size menu: open it unless it is already open.
            if crate::scenario::handle_at("library:size_small").is_none() {
                let button = crate::scenario::handle_at("library:size").expect("the card size button");
                h.step(&json!({"click": [button.x, button.y]})).unwrap();
                h.frames(3);
            }
            let segment = crate::scenario::handle_at(&format!("library:size_{}", size.id())).expect("the size's segment");
            h.step(&json!({"click": [segment.x, segment.y]})).unwrap();
            // Past the cards' slide to their new places.
            h.frames(30);
            assert_eq!(h.app.preferences.library_size, size);
            let f = crate::scenario::handle_at("library:Fasteners").unwrap();
            let a = crate::scenario::handle_at("library:adapter").unwrap();
            let b = crate::scenario::handle_at("library:bracket").unwrap();
            (f, a, b)
        };
        let (f, a, b) = at(&mut h, LibrarySize::Small);
        assert!((f.y - a.y).abs() < 1.0 && (a.y - b.y).abs() < 1.0, "small: three across {f:?} {a:?} {b:?}");
        let (f, a, b) = at(&mut h, LibrarySize::Medium);
        assert!((f.y - a.y).abs() < 1.0 && b.y - a.y > PartCardSize::Medium.picture(), "medium: two across {f:?} {a:?} {b:?}");
        let (f, a, _) = at(&mut h, LibrarySize::Large);
        assert!((f.x - a.x).abs() < 1.0 && a.y - f.y > PartCardSize::Large.picture(), "large: one across {f:?} {a:?}");
        let (f, a, _) = at(&mut h, LibrarySize::List);
        let row = Tokens::get().control_height;
        assert!((f.x - a.x).abs() < 1.0 && (a.y - f.y - row).abs() < 9.0, "list: a short row each {f:?} {a:?}");
    }

    /// No size control sits in the body; a small button at the folder row's end opens the four
    /// sizes, and picking one sets the size.
    #[test]
    fn the_card_size_is_a_menu_button_not_a_control_in_the_body() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        assert!(crate::scenario::handle_at("library:size_medium").is_none(), "no sizes in the body");
        let button = crate::scenario::handle_at("library:size").expect("the card size button");
        h.step(&json!({"click": [button.x, button.y]})).unwrap();
        h.frames(3);
        let large = crate::scenario::handle_at("library:size_large").expect("the menu shows the sizes");
        h.step(&json!({"click": [large.x, large.y]})).unwrap();
        h.frames(3);
        assert_eq!(h.app.preferences.library_size, LibrarySize::Large);
    }

    #[test]
    fn a_second_click_or_escape_lets_the_selected_card_go() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        // Past the cards' slide to their places, so the click lands on the card it aims at.
        h.frames(30);
        let at = crate::scenario::handle_at("library:adapter").expect("the STEP file's card");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        assert!(h.app.parts_library.selected.as_ref().is_some_and(|p| p.ends_with("adapter.step")), "a click selects the card");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        assert!(h.app.parts_library.selected.is_none(), "a second click lets it go");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.frames(2);
        assert!(h.app.parts_library.selected.is_some(), "a third click selects it again");
        h.step(&json!({"move": [at.x, at.y]})).unwrap();
        h.step(&json!({"key": "Escape"})).unwrap();
        h.frames(2);
        assert!(h.app.parts_library.selected.is_none(), "Escape over the library lets it go");
    }

    #[test]
    fn cards_widen_a_little_to_close_the_side_margins() {
        for size in [PartCardSize::Small, PartCardSize::Medium, PartCardSize::Large] {
            let gap = PartCardSize::gap();
            for room in (0..60).map(|step| size.width() + step as f32 * 7.0) {
                let grid = Grid::new(size, room, 0.0);
                let span = grid.width * grid.columns as f32 + gap * (grid.columns - 1) as f32;
                assert!(span <= room + 0.5, "{size:?} in {room}: {span} overflows");
                assert!(grid.width <= size.width() * CARD_STRETCH + 0.01, "{size:?} in {room}: {} too wide", grid.width);
                if grid.width < size.width() * CARD_STRETCH - 0.01 {
                    assert!(grid.left < 0.5, "{size:?} in {room}: margin {} left while the cards could still widen", grid.left);
                }
            }
        }
    }

    /// A wider panel fits more columns, centred, and the cards slide to their new places; a
    /// narrower one takes the columns away again. Cards widen at most a quarter.
    #[test]
    fn a_wider_panel_adds_columns_of_the_same_cards() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        let cards = || ["Fasteners", "adapter", "bracket"].map(|n| crate::scenario::handle_at(&format!("library:{n}")).expect(n));
        let gap = PartCardSize::gap();
        let pitch_ok =
            |pitch: f32| pitch >= PartCardSize::Medium.width() + gap - 1.0 && pitch <= PartCardSize::Medium.width() * CARD_STRETCH + gap + 1.0;
        let [f, a, b] = cards();
        assert!((f.y - a.y).abs() < 1.0 && b.y > a.y + PartCardSize::Medium.picture(), "two across at the default width {f:?} {a:?} {b:?}");
        assert!(pitch_ok(a.x - f.x), "the cards widen at most a little {f:?} {a:?}");
        let resize = |h: &mut crate::scenario::Harness, width: f32| {
            h.app
                .run_panel_command(
                    "panel.resize",
                    &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": width, "height": 400}, "thickness_only": true}),
                )
                .unwrap();
        };
        resize(&mut h, 700.0);
        h.frames(4);
        // The premise: at 700 wide the column is a grid, so the parts sit in a grid.
        let (_, outer) = placed(&h, "parts-library").expect("the library's section");
        assert!(outer.width() / outer.height() <= WIDE_RATIO, "the premise: a grid at 700 wide, outer {outer:?}");
        // bracket moves to the new third column: it slides in from the right along its new row.
        let [_, _, mid] = cards();
        h.frames(30);
        let [f2, a2, b2] = cards();
        assert!(mid.x > b2.x + 1.0 && (mid.y - b2.y).abs() < 1.0, "the new column slides in, not jumps {mid:?} -> {b2:?}");
        let (_, panel) = placed(&h, "parts-library").expect("the library's section");
        assert!((f2.y - a2.y).abs() < 1.0 && (a2.y - b2.y).abs() < 1.0, "three across when wide {f2:?} {a2:?} {b2:?}");
        assert!(
            pitch_ok(a2.x - f2.x) && ((b2.x - a2.x) - (a2.x - f2.x)).abs() < 1.0,
            "even columns, cards widened at most a little {f2:?} {a2:?} {b2:?}"
        );
        // Four Medium cards fit across 700 px, but there are three: the grid is centred on its
        // columns, so the row sits left of the middle by half a column at most.
        let columns = PartCardSize::Medium.columns_in(panel.width() - 2.0 * Tokens::get().space_8 - SCROLL_BAR);
        assert!(columns >= 4, "{columns} columns in {panel:?}");
        let middle = (f2.x + b2.x) / 2.0;
        assert!(middle < panel.center().x + 1.0 && middle > panel.left() + PartCardSize::Medium.width(), "centred columns {middle} in {panel:?}");
        resize(&mut h, CARD_WIDTH);
        h.frames(30);
        let [f3, a3, b3] = cards();
        assert!((f3.y - a3.y).abs() < 1.0 && b3.y > a3.y + PartCardSize::Medium.picture(), "back to two across {f3:?} {a3:?} {b3:?}");
    }

    /// Wider than 1.5 times its height is a row; exactly 1.5 times is still the grid.
    #[test]
    fn a_panel_much_wider_than_tall_is_one_row() {
        assert!(wide(900.0, 200.0));
        assert!(!wide(300.0, 700.0));
        assert!(!wide(750.0, 500.0), "exactly 1.5 times stays a grid");
        assert!(wide(751.0, 500.0));
    }

    /// The row draws its cards at the chosen size, the same card as the grid: the same picture and
    /// height, and at least the same width (the grid may widen a card to fill its column).
    #[test]
    fn the_row_draws_cards_at_the_chosen_size() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        let resize = |h: &mut crate::scenario::Harness, width: f32, height: f32| {
            h.app
                .run_panel_command(
                    "panel.resize",
                    &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": width, "height": height}}),
                )
                .unwrap();
            h.frames(30);
        };
        resize(&mut h, 900.0, 200.0);
        let row = h.app.parts_library.grid.expect("the row's grid");
        assert!(row.single_row && row.size == PartCardSize::Medium, "{row:?}");
        assert_eq!(row.width, PartCardSize::Medium.width());
        resize(&mut h, 300.0, 700.0);
        let tall = h.app.parts_library.grid.expect("the grid");
        assert!(!tall.single_row && tall.size == PartCardSize::Medium, "{tall:?}");
        assert!(tall.width >= row.width, "the grid card {tall:?} is no smaller than the row card {row:?}");
    }

    /// Docked low, the row's Large cards scroll up and down inside the panel rather than push the
    /// footer out of it.
    #[test]
    fn a_low_row_keeps_its_footer_inside_the_panel() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Large;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": 340.0, "height": 200.0}}),
            )
            .unwrap();
        h.frames(30);
        let (_, outer) = placed(&h, "parts-library").expect("the library's section");
        let footer = crate::scenario::handle_at("library:footer").expect("the footer");
        assert!(footer.y <= outer.bottom() && footer.y >= outer.top(), "footer {footer:?} outside {outer:?}");
    }

    /// List in a wide panel runs its names across one line; tall again, they stack.
    #[test]
    fn list_in_a_wide_panel_runs_its_names_across() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::List;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        let names = || ["Fasteners", "adapter", "bracket"].map(|n| crate::scenario::handle_at(&format!("library:{n}")).expect(n));
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": 900.0, "height": 200.0}}),
            )
            .unwrap();
        h.frames(30);
        let [f, a, b] = names();
        assert!((f.y - a.y).abs() < 1.0 && (a.y - b.y).abs() < 1.0 && f.x < a.x && a.x < b.x, "one line when wide {f:?} {a:?} {b:?}");
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": 300.0, "height": 700.0}}),
            )
            .unwrap();
        h.frames(30);
        let [f, a, b] = names();
        assert!(f.y < a.y && a.y < b.y && (f.x - a.x).abs() < 1.0, "stacked when tall {f:?} {a:?} {b:?}");
        // Back to a line: each name gets its own cell, and each one is clickable.
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": 900.0, "height": 200.0}}),
            )
            .unwrap();
        h.frames(30);
        let [f, a, b] = names();
        assert!(a.x - f.x >= LIST_ENTRY_WIDTH - 1.0 && b.x - a.x >= LIST_ENTRY_WIDTH - 1.0, "each name has its own width {f:?} {a:?} {b:?}");
        // bracket is a saved design (.solidcraft), adapter an export (.step): each click selects its own file.
        for (name, file) in [("adapter", "adapter.step"), ("bracket", "bracket.solidcraft")] {
            let at = crate::scenario::handle_at(&format!("library:{name}")).expect(name);
            h.step(&json!({"click": [at.x, at.y]})).unwrap();
            h.frames(3);
            assert!(h.app.parts_library.selected.as_ref().is_some_and(|p| p.ends_with(file)), "{name} is clickable");
        }
    }

    /// Every size picked from the card size menu takes, whichever size it is.
    #[test]
    fn every_card_size_pick_from_the_menu_takes() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        for size in [LibrarySize::Large, LibrarySize::List, LibrarySize::Medium] {
            // The menu may have closed on the last pick: open it again only if its sizes are not shown.
            if crate::scenario::handle_at("library:size_small").is_none() {
                let button = crate::scenario::handle_at("library:size").expect("the card size button");
                h.step(&json!({"click": [button.x, button.y]})).unwrap();
                h.frames(3);
            }
            let segment = crate::scenario::handle_at(&format!("library:size_{}", size.id())).expect("the size's segment");
            h.step(&json!({"click": [segment.x, segment.y]})).unwrap();
            h.frames(3);
            assert_eq!(h.app.preferences.library_size, size);
        }
    }

    /// A folder of `parts` STEP files in a subfolder of the test directory.
    fn folder_of(dir: &Path, name: &str, parts: usize) -> PathBuf {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        for i in 0..parts {
            std::fs::write(folder.join(format!("part-{i:02}.step")), "x").unwrap();
        }
        folder
    }

    /// A side dock `width` wide, its height left to the column.
    fn side_dock(h: &mut crate::scenario::Harness, width: f32) {
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": width, "height": 400.0}, "thickness_only": true}),
            )
            .unwrap();
        h.frames(30);
    }

    /// The library floated at a fixed size in the app.
    fn float_library(h: &mut crate::scenario::Harness, width: f32, height: f32) {
        h.app
            .run_panel_command(
                "panel.float",
                &json!({
                    "target": {"type": "instance", "id": "parts-library"},
                    "destination": {"type": "new_section", "section": "parts-library-float", "index": 0,
                        "location": {"type": "floating", "origin": {"x": 200.0, "y": 120.0}}, "size": {"width": width, "height": height}}
                }),
            )
            .unwrap();
        h.frames(30);
    }

    /// A host control clicked at its centre, as a person would click it.
    fn host_click(h: &mut crate::scenario::Harness, target: crate::panel_runtime::HostControlTarget) {
        let bounds = h
            .app
            .universal_panel_frame()
            .unwrap()
            .controls
            .iter()
            .find(|control| control.target == target)
            .unwrap_or_else(|| panic!("missing host control {target:?}"))
            .bounds;
        let at = egui::pos2(bounds.origin.x + bounds.size.width / 2.0, bounds.origin.y + bounds.size.height / 2.0);
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        h.frame_with(vec![egui::Event::PointerMoved(at)]);
        h.frame_with(vec![press(true)]);
        h.frame_with(vec![press(false)]);
        h.frames(2);
    }

    /// Reset height from the library's own menu.
    fn reset_height(h: &mut crate::scenario::Harness) {
        use crate::panel_runtime::{HostControlTarget, HostPointerTarget, HostSharedAction};
        let instance = solidcraft_engine::panels::InstanceId::new("parts-library").unwrap();
        host_click(h, HostControlTarget::Pointer(HostPointerTarget::Menu { instance: instance.clone() }));
        host_click(h, HostControlTarget::Shared { instance, action: HostSharedAction::ResetHeight });
        h.frames(30);
    }

    /// Docked at the side, the library fills the column's height. A folder of two parts and one of
    /// forty both stay a grid at that height: the layout does not stick as the folder grows.
    #[test]
    fn a_side_dock_fills_the_column_and_stays_a_grid_as_the_folder_grows() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let two = folder_of(&h.dir, "two", 2);
        let forty = folder_of(&h.dir, "forty", 40);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": two.to_string_lossy()})).unwrap();
        h.frames(30);
        side_dock(&mut h, 450.0);
        let (_, short_folder) = placed(&h, "parts-library").expect("the library's section");
        assert!(h.app.parts_library.grid.is_some_and(|g| !g.single_row), "a wide side dock is a grid");
        control(&mut h.app, &json!({"folder": forty.to_string_lossy()})).unwrap();
        h.frames(30);
        let (_, long_folder) = placed(&h, "parts-library").expect("the library's section");
        assert!(short_folder.height() > 300.0, "the side dock fills the column {short_folder:?}");
        assert!((short_folder.height() - long_folder.height()).abs() < 1.0, "the height does not follow the folder {short_folder:?} {long_folder:?}");
        assert!(h.app.parts_library.grid.is_some_and(|g| !g.single_row), "still a grid with forty parts");
    }

    /// Dragging the bottom edge up shortens the side dock, and a short wide dock is a row. Reset
    /// height restores the full column, and the grid.
    #[test]
    fn dragging_the_bottom_edge_shortens_the_side_dock_into_a_row_and_reset_restores_the_column() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let two = folder_of(&h.dir, "two", 2);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": two.to_string_lossy()})).unwrap();
        h.frames(30);
        side_dock(&mut h, 450.0);
        let (_, full) = placed(&h, "parts-library").expect("the library's section");
        let x = full.center().x;
        h.step(&json!({"drag": [[x, full.bottom() - 3.0], [x, full.top() + 200.0]], "steps": 12})).unwrap();
        h.frames(30);
        let (_, short) = placed(&h, "parts-library").expect("the library's section");
        assert!(short.height() < 250.0, "the drag shortened the dock {full:?} -> {short:?}");
        assert!(h.app.parts_library.grid.is_some_and(|g| g.single_row), "a short wide dock is a row");
        reset_height(&mut h);
        let (_, back) = placed(&h, "parts-library").expect("the library's section");
        assert!((back.height() - full.height()).abs() < 2.0, "reset restores the column {full:?} -> {back:?}");
        assert!(h.app.parts_library.grid.is_some_and(|g| !g.single_row), "the column is a grid again");
    }

    /// Widening the side dock across the threshold at one height changes the layout once, and it
    /// holds across frames at each width.
    #[test]
    fn a_width_drag_near_the_threshold_keeps_the_layout_across_frames() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let two = folder_of(&h.dir, "two", 2);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": two.to_string_lossy()})).unwrap();
        h.frames(30);
        side_dock(&mut h, 450.0);
        let (_, column) = placed(&h, "parts-library").expect("the library's section");
        let limit = WIDE_RATIO * column.height();
        let mut rows = Vec::new();
        for step in 0..12 {
            side_dock(&mut h, limit - 30.0 + step as f32 * 5.0);
            let mut frames = Vec::new();
            for _ in 0..3 {
                h.frames(1);
                frames.push(h.app.parts_library.grid.is_some_and(|g| g.single_row));
            }
            assert!(frames.iter().all(|f| *f == frames[0]), "stable at one width {frames:?}");
            rows.push(frames[0]);
        }
        let changes = rows.windows(2).filter(|pair| pair[0] != pair[1]).count();
        assert_eq!(changes, 1, "the layout switches once across the threshold {rows:?}");
        assert!(!rows[0] && *rows.last().unwrap(), "grid first, row last {rows:?}");
    }

    /// A wide floating window is a row, as a wide panel is anywhere the library is not a side column.
    #[test]
    fn a_wide_floating_window_gives_the_row() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let two = folder_of(&h.dir, "two", 2);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": two.to_string_lossy()})).unwrap();
        h.frames(30);
        float_library(&mut h, 900.0, 200.0);
        let (zone, _) = placed(&h, "parts-library").expect("the library's section");
        assert_eq!(zone, solidcraft_engine::panels::Zone::Floating);
        assert!(h.app.parts_library.grid.is_some_and(|g| g.single_row), "a wide floating window is a row");
    }

    /// Floating, the library keeps the size it was floated at, whatever its folder holds: the side fill
    /// does not reach a floating window, and an in-app floating window does not size to its content.
    #[test]
    fn a_floating_library_window_keeps_its_size_whatever_its_folder() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let two = folder_of(&h.dir, "two", 2);
        let forty = folder_of(&h.dir, "forty", 40);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": two.to_string_lossy()})).unwrap();
        h.frames(30);
        float_library(&mut h, 450.0, 900.0);
        let (_, few) = placed(&h, "parts-library").expect("the library's section");
        control(&mut h.app, &json!({"folder": forty.to_string_lossy()})).unwrap();
        h.frames(30);
        let (_, many) = placed(&h, "parts-library").expect("the library's section");
        assert!((few.height() - many.height()).abs() < 1.0, "the floating window keeps its size {few:?} -> {many:?}");
    }

    /// A plain wheel over a low row of Medium cards moves the row sideways: cards taller than the room
    /// left in a 200 px dock do not turn the wheel into a vertical scroll.
    #[test]
    fn a_wheel_over_a_low_row_of_medium_cards_moves_it_sideways() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        let forty = folder_of(&h.dir, "forty", 40);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Medium;
        control(&mut h.app, &json!({"folder": forty.to_string_lossy()})).unwrap();
        h.frames(30);
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": 900.0, "height": 200.0}}),
            )
            .unwrap();
        h.frames(30);
        let before = crate::scenario::handle_at("library:part-00").expect("the first card");
        h.call("ui.scroll", json!({"x": before.x, "y": before.y, "unit": "point", "delta": -40.0}));
        h.frames(30);
        let after = crate::scenario::handle_at("library:part-00").expect("the first card still in view");
        assert!(after.x < before.x - 1.0, "the row moved sideways {before:?} -> {after:?}");
        assert!((after.y - before.y).abs() < 1.0, "no vertical scroll {before:?} -> {after:?}");
    }

    /// A wheel tick over the row scrolls it sideways and leaves its height alone.
    #[test]
    fn a_wheel_over_the_row_scrolls_it_sideways() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Large;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        h.app
            .run_panel_command(
                "panel.resize",
                &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": 540.0, "height": 340.0}}),
            )
            .unwrap();
        h.frames(30);
        // Large cards overflow this row, and the panel is tall enough for them, so the row scrolls sideways.
        let before = crate::scenario::handle_at("library:Fasteners").expect("the first card");
        h.call("ui.scroll", json!({"x": before.x, "y": before.y, "unit": "point", "delta": -40.0}));
        h.frames(30);
        let after = crate::scenario::handle_at("library:Fasteners").expect("the first card still in view");
        assert!(after.x < before.x - 1.0, "the row scrolled sideways {before:?} -> {after:?}");
        assert!((after.y - before.y).abs() < 1.0, "the height stayed {before:?} -> {after:?}");
    }

    /// Docked wide, the parts sit in one row, and a row too long for the panel scrolls across;
    /// tall again, they are the grid, and the switch goes both ways.
    #[test]
    fn a_wide_panel_lays_the_parts_out_in_one_row_and_a_tall_one_in_a_grid() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.preferences.library_size = LibrarySize::Small;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(30);
        let resize = |h: &mut crate::scenario::Harness, width: f32, height: f32| {
            h.app
                .run_panel_command(
                    "panel.resize",
                    &json!({"target": {"type": "instance", "id": "parts-library"}, "size": {"width": width, "height": height}}),
                )
                .unwrap();
            h.frames(30);
        };
        let cards = || ["Fasteners", "adapter", "bracket"].map(|n| crate::scenario::handle_at(&format!("library:{n}")).expect(n));
        resize(&mut h, 900.0, 200.0);
        let [f, a, b] = cards();
        assert!((f.y - a.y).abs() < 1.0 && (a.y - b.y).abs() < 1.0 && f.x < a.x && a.x < b.x, "one row when wide {f:?} {a:?} {b:?}");
        assert!(h.app.parts_library.grid.is_some_and(|g| g.single_row));
        resize(&mut h, 300.0, 700.0);
        let [f, a, b] = cards();
        // Two Small columns fit in 300 px, so bracket wraps to a lower row: a grid, not a row.
        assert!(b.y > f.y + 1.0, "a grid when tall {f:?} {a:?} {b:?}");
        assert!(h.app.parts_library.grid.is_some_and(|g| !g.single_row));
        resize(&mut h, 900.0, 200.0);
        let [f, a, b] = cards();
        assert!((f.y - a.y).abs() < 1.0 && (a.y - b.y).abs() < 1.0, "back to one row {f:?} {a:?} {b:?}");
    }

    /// Where the shared host placed `instance` this frame: its zone and outer rect.
    fn placed(h: &crate::scenario::Harness, instance: &str) -> Option<(solidcraft_engine::panels::Zone, egui::Rect)> {
        let frame = h.app.universal_panel_frame()?;
        frame.layout.sections.iter().find(|s| s.instance.0 == instance).map(|s| (s.zone, crate::panel_runtime::egui_rect(s.outer)))
    }

    /// Whether the layout asks for the library panel to be open.
    fn requested_open(h: &crate::scenario::Harness) -> bool {
        h.app.panel_runtime.as_ref().is_some_and(|integration| {
            integration.runtime().layout().layout().instances.iter().any(|instance| instance.id.0 == "parts-library" && instance.requested_open)
        })
    }

    /// The library is a shared panel: docked left, in its own column at the window's edge outside
    /// the Browser, filling the column's height whatever its folder holds, with its controls inside
    /// it.
    #[test]
    fn the_library_is_a_shared_panel_left_of_the_browser() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(6);
        assert!(requested_open(&h), "the toggle opens the shared panel");
        let (zone, card) = placed(&h, "parts-library").expect("the library's section");
        assert_eq!(zone, solidcraft_engine::panels::Zone::Left);
        let (_, browser) = placed(&h, "browser").expect("the Browser's section");
        assert!(card.right() <= browser.left() + 0.5, "the library is outside the Browser: {card:?} {browser:?}");
        assert!(h.app.parts_library.shown.is_some_and(|body| card.contains(body.center())), "its body paints inside its section");
        for what in ["folder", "search"] {
            let at = crate::scenario::handle_at(&format!("library:{what}")).expect(what);
            assert!(card.contains(at), "{what} inside the panel");
        }
        let bottom = card.bottom();
        control(&mut h.app, &json!({"subfolder": "Fasteners"})).unwrap();
        h.frames(6);
        let (_, card) = placed(&h, "parts-library").expect("the library's section");
        assert!((card.bottom() - bottom).abs() < 0.5, "fewer parts, the same column's height: {bottom} -> {}", card.bottom());
        assert!(crate::scenario::handle_at("library:up").is_some_and(|at| card.contains(at)), "Up inside the panel");
    }

    /// `view.parts_library` opens and closes the panel; closing it from the shared host clears
    /// the preference too, and the header actions are the library's. It is no longer on the Insert
    /// tab: the app bar's documents button shows it.
    #[test]
    fn the_command_opens_and_closes_the_card() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let on_insert = crate::workspace::SECTIONS.iter().any(|s| s.ids.contains(&"view.parts_library"));
        assert!(!on_insert, "not on the ribbon");
        h.app.run("view.parts_library", json!({})).unwrap();
        h.frames(4);
        assert!(h.app.preferences.library_open && requested_open(&h) && h.app.parts_library.shown.is_some(), "opened");
        assert!(crate::scenario::handle_at("library:choose").is_some(), "with no folder it offers Choose folder…");
        h.app.run("view.parts_library", json!({})).unwrap();
        h.frames(4);
        assert!(!h.app.preferences.library_open && !requested_open(&h) && h.app.parts_library.shown.is_none(), "closed");
        h.app.run("view.parts_library", json!({"visible": true})).unwrap();
        h.frames(4);
        assert!(requested_open(&h), "open again");
        let instance = solidcraft_engine::panels::InstanceId::new("parts-library").unwrap();
        h.app
            .dispatch_panel_layout(solidcraft_engine::panels::LayoutAction::Apply {
                expected_revision: None,
                mutations: vec![solidcraft_engine::panels::Mutation::Close { instance }],
            })
            .unwrap();
        h.frames(4);
        assert!(!h.app.preferences.library_open, "the host's close clears the preference");
        assert!(h.app.parts_library.shown.is_none(), "and the panel is gone");
    }

    /// #44883: a row of the ⋯ menu opens the folder shown, a subfolder too, in the file manager. With
    /// no folder chosen it is off, and a host with no file manager doesn't have it.
    #[test]
    fn the_shown_folder_opens_in_the_file_manager() {
        let instance = solidcraft_engine::panels::InstanceId::new("parts-library").unwrap();
        let action = |h: &crate::scenario::Harness| {
            let panel = h.app.panel_runtime.as_ref().unwrap().runtime().instance_presentation(&instance).unwrap();
            panel.actions.iter().find(|a| a.id.0 == OPEN_FOLDER).map(|a| a.enabled)
        };
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        h.app.home.open = false;
        h.app.run("view.parts_library", json!({"visible": true})).unwrap();
        h.frames(4);
        assert_eq!(action(&h), None, "nothing to open a folder in");
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = opened.clone();
        h.app.services.show_in_folder = Some(Box::new(move |path| seen.borrow_mut().push(PathBuf::from(path))));
        h.frames(4);
        assert_eq!(action(&h), Some(false), "no folder chosen");
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(4);
        assert_eq!(action(&h), Some(true));
        header_action(&mut h.app, OPEN_FOLDER);
        control(&mut h.app, &json!({"subfolder": "Fasteners"})).unwrap();
        h.frames(4);
        header_action(&mut h.app, OPEN_FOLDER);
        assert_eq!(*opened.borrow(), [h.dir.clone(), h.dir.join("Fasteners")]);
    }

    /// The app bar's documents button (`|||`, left of Home and File) shows and hides the parts
    /// library, in the left-hand place the documents browser had; the keyboard works it too, and
    /// the Start page has no button.
    #[test]
    fn the_app_bar_documents_button_shows_and_hides_the_library() {
        let mut h = crate::scenario::Harness::new();
        h.app.services.pick_folder = Some(Box::new(|_: &str| Box::pin(std::future::ready(None))));
        h.app.home.open = false;
        h.frames(3);
        assert!(!h.app.preferences.library_open, "hidden until asked for");
        let toggle = crate::scenario::rect_of("library:toggle").expect("the documents button");
        let home = crate::scenario::rect_of("appbar:home").unwrap();
        let file = crate::scenario::rect_of("appbar:file").unwrap();
        assert!(toggle.right() < home.left() && home.right() <= file.left(), "{toggle:?} {home:?} {file:?}");
        assert!(h.widget("Show parts library").is_some(), "it is named for what it does");
        h.step(&json!({"click": {"handle": "library:toggle"}})).unwrap();
        h.frames(4);
        assert!(h.app.preferences.library_open && requested_open(&h), "shown");
        let (zone, card) = placed(&h, "parts-library").expect("the library's section");
        assert_eq!(zone, solidcraft_engine::panels::Zone::Left);
        let viewport = h.app.viewport.rect.unwrap();
        assert!(card.left() <= viewport.left() + 16.0 && card.right() < viewport.center().x, "at the view's left edge: {card:?} {viewport:?}");
        assert!(toggle.bottom() <= card.top(), "under the app bar");
        assert!(h.widget("Hide parts library").is_some());
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(4);
        assert!(!h.app.preferences.library_open && !requested_open(&h), "Enter on the focused button hides it");
        assert_eq!(crate::scenario::rect_of("library:toggle"), Some(toggle), "the button stays put");
        h.app.home.open = true;
        h.frames(3);
        assert!(crate::scenario::rect_of("library:toggle").is_none(), "no button on the Start page");
    }

    /// Whether the search field was drawn in the folder's row, not in one of its own under it.
    fn search_beside_the_folder() -> bool {
        let at = |what: &str| crate::scenario::handle_at(&format!("library:{what}")).unwrap_or_else(|| panic!("no {what}"));
        (at("search").y - at("folder").y).abs() < Tokens::get().control_height / 2.0
    }

    /// A folder of 23 parts named `name`, shown in the library with the Start page closed.
    fn library_of(name: &str) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        let folder = folder_of(&h.dir, name, 23);
        h.app.home.open = false;
        control(&mut h.app, &json!({"folder": folder.to_string_lossy()})).unwrap();
        h.frames(30);
        h
    }

    /// Wide, the search field fills the folder's row between the folder and the count, and the cards
    /// move up into the row it leaves (#39503). At the default width it keeps a row of its own.
    #[test]
    fn a_wide_panel_has_its_search_in_the_folder_row() {
        let mut h = library_of("P");
        h.app.preferences.library_size = LibrarySize::List;
        h.frames(3);
        assert!(!search_beside_the_folder(), "its own row at the default width, even for a short name");
        let below =
            || crate::scenario::handle_at("library:part-00").expect("the first part").y - crate::scenario::handle_at("library:folder").unwrap().y;
        let two_rows = below();
        side_dock(&mut h, 700.0);
        assert!(search_beside_the_folder(), "in the folder's row in a wide panel");
        let rect = |what: &str| crate::scenario::rect_of(&format!("library:{what}")).unwrap_or_else(|| panic!("no {what}"));
        let (folder, search, count) = (rect("folder"), rect("search"), rect("count"));
        let gap = Tokens::get().space_8;
        assert!((search.left() - folder.right() - gap).abs() < 1.0, "starts at the folder: {folder:?} {search:?}");
        assert!((gap - 1.0..gap + 12.0).contains(&(count.left() - search.right())), "ends at the count: {search:?} {count:?}");
        assert!(two_rows - below() > search.height(), "the parts move up into the search's old row: {two_rows} {}", below());
        // Fewer matches make a shorter count, and leave the field where it is.
        h.app.parts_library.filter = "part-07".into();
        h.frames(2);
        assert_eq!(item_count(&h.app), "1 item");
        assert_eq!(rect("search"), search, "the field does not move as the count changes");
    }

    /// Dragged wider a little at a time, the search changes rows once and is steady at each width;
    /// the text typed and the keyboard focus go with it, both ways.
    #[test]
    fn the_search_keeps_its_text_and_focus_as_it_changes_rows() {
        let mut h = library_of("Personal");
        side_dock(&mut h, 330.0);
        let at = crate::scenario::handle_at("library:search").expect("the search");
        h.step(&json!({"click": [at.x, at.y]})).unwrap();
        h.step(&json!({"text": "part"})).unwrap();
        h.frames(2);
        let focused = |h: &crate::scenario::Harness| h.ctx.memory(|m| m.has_focus(egui::Id::unique("library_search")));
        assert!(focused(&h) && h.app.parts_library.filter == "part", "typed into the field");
        let mut widths: Vec<f32> = (0..12).map(|step| 330.0 + step as f32 * 12.0).collect();
        for direction in ["wider", "narrower"] {
            let mut rows = Vec::new();
            for width in &widths {
                side_dock(&mut h, *width);
                let mut frames = Vec::new();
                for _ in 0..3 {
                    h.frames(1);
                    frames.push(search_beside_the_folder());
                    assert!(focused(&h), "{direction}: the focus is lost at {width}");
                }
                assert!(frames.iter().all(|f| *f == frames[0]), "{direction}: not steady at {width}: {frames:?}");
                rows.push(frames[0]);
            }
            assert_eq!(rows.windows(2).filter(|pair| pair[0] != pair[1]).count(), 1, "{direction}: changes rows once {rows:?}");
            assert_eq!(rows[0], direction == "narrower", "{direction}: beside the folder only when wide {rows:?}");
            // Still at the end of the text: what is typed next goes on from there.
            h.step(&json!({"text": "-0"})).unwrap();
            h.frames(2);
            widths.reverse();
        }
        assert_eq!(h.app.parts_library.filter, "part-0-0");
    }

    /// What the row holds decides: where a short name leaves room for the search, a long one, a
    /// subfolder's path or longer words do not, and nothing in the row is cut short or overlaps.
    #[test]
    fn a_long_name_keeps_the_search_in_its_own_row() {
        let first = |h: &mut crate::scenario::Harness| {
            (0..30).map(|step| 330.0 + step as f32 * 20.0).find(|width| {
                side_dock(h, *width);
                let beside = search_beside_the_folder();
                if beside {
                    let rect = |what: &str| crate::scenario::rect_of(&format!("library:{what}")).unwrap_or_else(|| panic!("no {what}"));
                    let (folder, search, count) = (rect("folder"), rect("search"), rect("count"));
                    assert!(folder.right() < search.left() && search.right() < count.left(), "{folder:?} {search:?} {count:?}");
                    assert!(search.width() >= SEARCH_WIDTH - 1.0, "room to type: {search:?}");
                }
                beside
            })
        };
        let short = first(&mut library_of("Personal")).expect("a short name fits");
        let long = first(&mut library_of("Personal parts for the workshop")).expect("a long name fits when wider");
        assert!(long > short + 50.0, "a longer name needs a wider panel: {short} {long}");

        let mut h = library_of("Personal");
        let inside = PathBuf::from(&h.app.preferences.library_folder).join("Fasteners and washers");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(inside.join("washer.step"), "x").unwrap();
        control(&mut h.app, &json!({"subfolder": "Fasteners and washers"})).unwrap();
        h.frames(30);
        let deeper = first(&mut h).expect("a path fits when wider");
        assert!(deeper > short + 50.0, "the path's end takes room too: {short} {deeper}");

        crate::i18n::install();
        let mut h = library_of("Personal");
        h.app.preferences.language = "ru".into();
        let _language = solidcraft_ui_text::scope("ru");
        h.frames(3);
        let russian = first(&mut h).expect("longer words fit when wider");
        assert!(russian > short, "a longer count needs a wider panel: {short} {russian}");
    }

    /// Tab goes along the row as it looks: the folder, the search, the card size.
    #[test]
    fn tab_follows_the_folder_row() {
        let mut h = library_of("Personal");
        side_dock(&mut h, 700.0);
        assert!(search_beside_the_folder());
        let search = crate::scenario::handle_at("library:search").expect("the search");
        h.step(&json!({"click": [search.x, search.y]})).unwrap();
        h.frames(2);
        let mut tab = |modifiers| {
            h.frame_with_modifiers(
                [true, false].map(|pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers }).to_vec(),
                modifiers,
            );
            h.frames(2);
            let id = h.ctx.memory(|m| m.focused()).expect("a focused control");
            h.ctx.read_response(id).expect("the focused control's place").rect.center()
        };
        let is = |at: egui::Pos2, what: &str| {
            let want = crate::scenario::handle_at(&format!("library:{what}")).unwrap_or_else(|| panic!("no {what}"));
            assert!(at.distance(want) < 1.0, "{what}: {at:?} {want:?}");
        };
        is(tab(egui::Modifiers::NONE), "size");
        is(tab(egui::Modifiers::SHIFT), "search");
        is(tab(egui::Modifiers::SHIFT), "folder");
    }

    /// A search that leaves nothing says so and clears with one click; the count follows it.
    #[test]
    fn a_search_with_no_match_clears_with_one_click() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(3);
        assert_eq!(item_count(&h.app), "3 items");
        h.app.parts_library.filter = "brack".into();
        assert_eq!(item_count(&h.app), "1 item", "the search's count, singular");
        h.app.parts_library.filter = "zzz".into();
        h.frames(2);
        let clear = crate::scenario::handle_at("library:clear_search").expect("Clear search");
        h.step(&json!({"click": [clear.x, clear.y]})).unwrap();
        h.frames(2);
        assert!(h.app.parts_library.filter.is_empty() && crate::scenario::handle_at("library:bracket").is_some(), "cleared");
    }

    /// A folder that can't be read keeps its path and offers Try again.
    #[test]
    fn a_folder_that_cannot_be_read_says_so() {
        let mut h = crate::scenario::Harness::new();
        let gone = h.dir.join("gone");
        std::fs::create_dir_all(&gone).unwrap();
        control(&mut h.app, &json!({"folder": gone.to_string_lossy()})).unwrap();
        std::fs::remove_dir(&gone).unwrap();
        let ctx = h.ctx.clone();
        refresh(&mut h.app, &ctx, true);
        for _ in 0..50 {
            h.frames(1);
            if h.app.parts_library.error.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(h.app.parts_library.error.is_some(), "unreadable");
        h.frames(2);
        assert!(h.widget(tr!("parts_library.try_again")).is_some(), "Try again");
        assert_eq!(h.app.preferences.library_folder, gone.to_string_lossy(), "the path is kept");
    }

    /// A card let go over the library card (a click, or a drag back to where it started) inserts
    /// nothing, though the view lies under it; let go over the view, it inserts.
    #[test]
    fn a_card_inserts_only_when_let_go_over_the_view() {
        let mut h = crate::scenario::Harness::new();
        parts(&h.dir);
        control(&mut h.app, &json!({"folder": h.dir.to_string_lossy()})).unwrap();
        h.frames(3);
        let card = h.app.parts_library.shown.expect("the card is drawn");
        let links =
            |h: &mut crate::scenario::Harness| h.app.session.execute("component.links", &json!({})).unwrap()["links"].as_array().map_or(0, Vec::len);
        let bracket = h.dir.join("bracket.solidcraft");
        let right = h.app.shell.browser.map_or(card.right(), |b| b.right());
        for (at, inserted) in [(card.center(), 0), (egui::pos2(right + 200.0, card.center().y), 1)] {
            egui::DragAndDrop::set_payload(&h.ctx, Dragged(bracket.clone()));
            h.step(&json!({"click": [at.x, at.y]})).unwrap();
            h.frames(2);
            assert_eq!(links(&mut h), inserted, "let go at {at:?} (card {card:?})");
        }
    }
}
