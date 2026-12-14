//! The Hub panel: a full-height panel at the window's left, under the application bar, to browse
//! the projects the user added: folders on this computer or a share, and later other
//! storage. The bar's nine-square button, right of Home, opens and closes it, on the Start page and
//! beside a design, and the rest of the window makes room for it.
//!
//! Each project reads a data source ([`source`]); the gear in the header opens the hub's settings
//! ([`settings`]), where projects are added and given their synchronisation. The panel never
//! touches storage itself: it reads a project's [`tree::Tree`] from its source on a worker thread,
//! asks the source for every change, then reads the project again.
//!
//! Versioning is not connected yet: no source keeps versions ([`source::Caps::versions`]), so the
//! version controls are shown disabled.

pub mod config;
pub(crate) mod control;
mod details;
mod items;
mod settings;
pub mod source;
mod transfer;
pub mod tree;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};

use egui::{Align2, Color32, FontId, Id, Rect, Ui, UiBuilder, Vec2, pos2, vec2};
use serde_json::json;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _, Carry, Container, Crumb, Edge, Item, Menu, PartCardSize, Surface};
use config::ProjectConfig;
use source::{Caps, Fetched, Source, SourceError};
use tree::{MoveError, NameError, NodeId, Tree};

const WIDTH: f32 = 348.0;
const MIN_WIDTH: f32 = 300.0;
const MAX_WIDTH: f32 = 640.0;
const HEADER: f32 = 42.0;
const FOOTER: f32 = 28.0;
const LARGE_ROW: f32 = 66.0;

/// Seconds: the panel's slide.
const OPEN_S: f32 = 0.22;
/// Seconds a design saved by Add, or opened to be drawn, may take before the panel stops waiting.
const WAIT_S: f64 = 120.0;

/// How the panel lays its folders and files out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// A picture, the name, and when it was saved.
    #[default]
    Large,
    /// One line each.
    Compact,
    Grid,
    /// The whole project, its folders folding in place.
    Tree,
}

impl View {
    const ALL: [View; 4] = [View::Large, View::Compact, View::Grid, View::Tree];
}

/// A name being typed: a new folder's, or (`node`) another one for a folder or file.
struct Edit {
    node: Option<NodeId>,
    text: String,
    error: Option<NameError>,
    focused: bool,
}

/// Items on their way to their places: from where they were, or, for one that was not there,
/// fading in from `shift` points to the side.
struct Motion {
    from: HashMap<NodeId, Rect>,
    shift: f32,
    start: f64,
}

/// What a file being fetched is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    Open,
    /// Open the design and give it a new drawing sheet.
    Draw,
    /// Place it in the design that is open.
    Insert,
}

/// Something on its way to another folder, maybe in another project: a copy, or (`moving`) the
/// thing itself.
#[derive(Clone, Debug)]
struct Carried {
    project: usize,
    location: String,
    name: String,
    folder: bool,
    moving: bool,
}

/// A file being made ready by its source, to open or insert when it is.
struct Opening {
    location: String,
    name: String,
    purpose: Purpose,
    fetched: Receiver<Result<Fetched, SourceError>>,
}

/// A change a source is making: when it is done, the project is read again and what it made is
/// pointed out.
struct Change {
    project: usize,
    done: Receiver<Result<Option<String>, SourceError>>,
}

/// A change to a project's files, run on a worker with the project's source.
type Job = Box<dyn FnOnce(&dyn Source) -> Result<Option<String>, SourceError> + Send>;

/// Where an item goes, from the list's top left, and how deep in the tree it is.
struct Place {
    id: NodeId,
    rect: Rect,
    depth: usize,
}

/// One project of the hub: its settings, its source, and what the source read last.
pub(crate) struct Project {
    pub config: ProjectConfig,
    source: Result<Arc<dyn Source>, SourceError>,
    tree: Tree,
    /// It has been read at least once.
    scanned: bool,
    /// Why the last read failed.
    error: Option<String>,
    scanning: Option<Receiver<Result<Tree, SourceError>>>,
    /// When it was last read (the window's clock), for automatic synchronisation.
    last_scan: Option<f64>,
    /// What to point out once the project has been read again.
    point_out: Option<String>,
}

impl Project {
    fn new(config: ProjectConfig, context: &source::SourceContext) -> Self {
        let source = match source::source_type(&config.source) {
            Some(kind) if kind.available() => kind.create(&config.settings, context),
            _ => Err(SourceError::Refused(tr!("hub.unknown_source", source = &config.source))),
        };
        Project::with_source(config, source)
    }

    pub(crate) fn with_source(config: ProjectConfig, source: Result<Arc<dyn Source>, SourceError>) -> Self {
        let error = source.as_ref().err().map(ToString::to_string);
        Project { config, source, tree: Tree::new(), scanned: false, error, scanning: None, last_scan: None, point_out: None }
    }

    fn caps(&self) -> Caps {
        self.source.as_ref().map(|s| s.caps()).unwrap_or_default()
    }

    fn source(&self) -> Option<Arc<dyn Source>> {
        self.source.as_ref().ok().cloned()
    }

    /// Read the project again, unless it is being read.
    fn scan(&mut self, now: f64) {
        let Some(source) = self.source() else { return };
        if self.scanning.is_none() {
            self.scanning = Some(work("hub scan", move || source.scan()));
            self.last_scan = Some(now);
        }
    }

    /// The folder on this computer the project lives in, when it is one.
    fn local_root(&self) -> Option<PathBuf> {
        self.source.as_ref().ok()?.local_root()
    }

    /// The file or folder `location` on this computer, when the project is a folder here.
    fn local_path(&self, location: &str) -> Option<PathBuf> {
        Some(location.split('/').filter(|part| !part.is_empty()).fold(self.local_root()?, |path, part| path.join(part)))
    }
}

/// Run `job` on a worker thread (at once in the browser, which has none) and give the receiver of
/// its result. A job that panics, or a thread that can't start, leaves the receiver disconnected.
fn work<T: Send + 'static>(name: &str, job: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (send, receive) = std::sync::mpsc::channel();
    let run = move || {
        if let Ok(result) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) {
            let _ = send.send(result);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = std::thread::Builder::new().name(name.into()).spawn(run);
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        run();
    }
    receive
}

/// A picture of a file, by its path on this computer: the file's modification it was drawn for,
/// and the picture (`None` while it is drawn, or when it has none).
type Pictures = HashMap<PathBuf, (Option<std::time::SystemTime>, Option<Arc<ui_kit::PreviewTextures>>)>;

#[derive(Default)]
pub struct HubState {
    pub open: bool,
    /// The panel's width once someone has dragged its edge.
    width: Option<f32>,
    /// The projects, made from the preferences the first time the panel opens.
    projects: Vec<Project>,
    loaded: bool,
    active: usize,
    /// The folder shown; `None` at the top of the project.
    folder: Option<NodeId>,
    view: View,
    searching: bool,
    query: String,
    /// The search has just opened: its field takes the focus once it is there.
    focus_search: bool,
    selected: Option<NodeId>,
    unfolded: HashSet<NodeId>,
    edit: Option<Edit>,
    pictures: Pictures,
    /// Files waiting for their pictures, and the worker drawing some.
    picture_queue: Vec<PathBuf>,
    picturing: Option<Receiver<Vec<(PathBuf, Option<ui_kit::PreviewImage>)>>>,
    /// The item just made or changed, lit for a moment.
    flash: Option<(NodeId, f64)>,
    motion: Option<Motion>,
    /// Where the items were drawn last frame.
    places: HashMap<NodeId, Rect>,
    opening: Option<Opening>,
    change: Option<Change>,
    /// Changes asked for while another runs: each starts when the one before is done, so none is
    /// dropped.
    queued: std::collections::VecDeque<(usize, Arc<dyn Source>, Job)>,
    /// A design saved into a project by Add: the project, the file, and since when.
    adding: Option<(usize, PathBuf, f64)>,
    /// A design being opened to be drawn: its path, and since when.
    draw_after: Option<(String, f64)>,
    /// The design whose card is open.
    details: Option<details::Details>,
    carried: Option<Carried>,
    /// What the confirmation asks to delete.
    deleting: Option<NodeId>,
    /// The settings window, while it is open.
    settings: Option<settings::Draft>,
    /// A copy into another project, from its summary to its end.
    transfer: Option<transfer::Transfer>,
    /// The projects changed in the preferences: make their sources again.
    reload: bool,
    /// `ui.hub` asked to show this project, by id.
    show_project: Option<String>,
    /// `ui.hub` asked to read every project again.
    refresh_all: bool,
    /// Where the panel was drawn last frame: a file let go over it is not dropped in the view.
    shown: Option<Rect>,
}

/// What was asked of an item this frame.
enum Act {
    Show(Option<NodeId>),
    Fold(NodeId),
    Select(NodeId),
    Open(NodeId),
    Rename(NodeId),
    /// Open or close a design's card.
    Details(NodeId),
    /// Copy something, or (`true`) move it, to a folder still to be chosen.
    Carry(NodeId, bool),
    Delete(NodeId),
    CreateDrawing(NodeId),
    Insert(NodeId),
}

impl HubState {
    fn project(&self) -> Option<&Project> {
        self.projects.get(self.active)
    }

    fn tree(&self) -> Option<&Tree> {
        self.project().map(|p| &p.tree)
    }

    fn caps(&self) -> Caps {
        self.project().map(Project::caps).unwrap_or_default()
    }

    /// The project's name, as the panel shows it.
    fn name(&self) -> &str {
        self.project().map_or("", |p| p.config.name.as_str())
    }

    /// The query, when there is one to look for.
    fn query(&self) -> Option<&str> {
        Some(self.query.trim()).filter(|q| self.searching && !q.is_empty())
    }

    /// The view drawn: a search lists what it finds, so the tree gives way to lines.
    fn shown_view(&self) -> View {
        if self.view == View::Tree && self.query().is_some() { View::Compact } else { self.view }
    }

    /// Let the items glide from where they are to where the next layout puts them.
    fn rearrange(&mut self, now: f64) {
        self.motion = Some(Motion { from: self.places.clone(), shift: 0.0, start: now });
    }

    /// Show `folder`; its items come in from the right on the way down, from the left on the way up.
    fn show_folder(&mut self, folder: Option<NodeId>, now: f64) {
        // A folder found by a search is shown itself, not the search's results.
        self.query.clear();
        if self.folder == folder {
            return;
        }
        let depth = |id| self.tree().map_or(0, |tree| tree.path(id).len());
        let shift = if depth(folder) >= depth(self.folder) { 56.0 } else { -56.0 };
        self.folder = folder;
        self.selected = None;
        self.edit = None;
        self.details = None;
        if self.view != View::Tree {
            self.motion = Some(Motion { from: HashMap::new(), shift, start: now });
        }
    }

    fn switch(&mut self, project: usize, now: f64) {
        if project == self.active || project >= self.projects.len() {
            return;
        }
        // What is carried stays carried: it can be put in a folder of the other project.
        (self.active, self.folder, self.selected, self.edit, self.flash) = (project, None, None, None, None);
        (self.details, self.deleting) = (None, None);
        self.unfolded.clear();
        self.query.clear();
        self.motion = Some(Motion { from: HashMap::new(), shift: 56.0, start: now });
        if let Some(project) = self.projects.get_mut(project)
            && !project.scanned
        {
            project.scan(now);
        }
    }

    /// Unfold the folders above `id`, so the tree shows it.
    fn reveal(&mut self, id: NodeId) {
        let above = self.tree().map(|tree| tree.path(tree.node(id).and_then(|n| n.parent))).unwrap_or_default();
        self.unfolded.extend(above);
    }

    /// Show what was just made or changed: select it and light it up.
    fn point_out(&mut self, id: NodeId, now: f64) {
        self.reveal(id);
        self.selected = Some(id);
        self.flash = Some((id, now));
    }

    /// Ask the active project's source for a change, on a worker thread.
    fn change(&mut self, job: impl FnOnce(&dyn Source) -> Result<Option<String>, SourceError> + Send + 'static) {
        let Some(source) = self.project().and_then(Project::source) else { return };
        self.queued.push_back((self.active, source, Box::new(job)));
        self.start_change();
    }

    /// Start the next change asked for, unless one runs.
    fn start_change(&mut self) {
        if self.change.is_some() {
            return;
        }
        let Some((project, source, job)) = self.queued.pop_front() else { return };
        let done = work("hub change", move || job(source.as_ref()));
        self.change = Some(Change { project, done });
    }

    /// Copy the file at `from` into the folder shown, under a free name.
    pub(crate) fn import_file(&mut self, from: PathBuf) {
        let folder = self.tree().and_then(|t| t.location_of(self.folder)).map(str::to_string);
        let Some(name) = from.file_name().map(|n| n.to_string_lossy().into_owned()) else { return };
        self.change(move |source| {
            let path = Path::new(&name);
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let free = (1..1000)
                .map(|n| if n < 2 { name.clone() } else { format!("{stem} {n}{ext}") })
                .find(|candidate| !source.exists(folder.as_deref(), candidate))
                .ok_or_else(|| SourceError::Exists(name.clone()))?;
            source.write_file(folder.as_deref(), &free, &from, source::Conflict::Refuse).map(Some)
        });
    }

    /// Put what is being carried in the folder shown: a move or copy within its project, or a
    /// copy, with what it depends on, into this one.
    fn put_down(&mut self) {
        let Some(carried) = self.carried.take() else { return };
        let to = self.tree().and_then(|t| t.location_of(self.folder)).map(str::to_string);
        if carried.project == self.active {
            let location = carried.location.clone();
            if carried.moving {
                self.change(move |source| source.move_to(&location, to.as_deref()).map(Some));
            } else {
                self.change(move |source| source.copy(&location, to.as_deref()).map(Some));
            }
            return;
        }
        let from = self.projects.get(carried.project).and_then(Project::source);
        let into = self.project().and_then(Project::source);
        if let (Some(from), Some(into)) = (from, into) {
            let id = self.project().map(|p| p.config.id.clone()).unwrap_or_default();
            let name = self.name().to_string();
            self.transfer = Some(transfer::start(from, carried.location, carried.folder, into, to, (id, name)));
        }
    }

    /// Keep the name being typed. `false` while it can't be kept, its reason beside it.
    fn commit(&mut self) -> bool {
        let (Some(edit), Some(tree)) = (&mut self.edit, self.projects.get(self.active).map(|p| &p.tree)) else { return true };
        let parent = match edit.node {
            Some(id) => tree.node(id).and_then(|n| n.parent),
            None => self.folder,
        };
        let name = match tree.checked_name(parent, &edit.text, edit.node) {
            Ok(name) => name,
            Err(error) => {
                edit.error = Some(error);
                return false;
            }
        };
        let renamed = edit.node.and_then(|id| tree.node(id)).map(|n| n.location.clone());
        let parent = tree.location_of(parent).map(str::to_string);
        self.edit = None;
        match renamed {
            Some(location) => self.change(move |source| source.rename(&location, &name).map(Some)),
            None => self.change(move |source| source.create_folder(parent.as_deref(), &name).map(Some)),
        }
        true
    }

    /// Where every item goes in a list `width` wide, and the list's height.
    fn layout(&self, width: f32) -> (Vec<Place>, f32) {
        let Some(tree) = self.tree() else { return (Vec::new(), 0.0) };
        let t = Tokens::get();
        let view = self.shown_view();
        let rows = match (view, self.query()) {
            (View::Tree, _) => {
                let mut rows = Vec::new();
                unfold(tree, None, 0, &self.unfolded, &mut rows);
                rows
            }
            (_, Some(query)) => tree.search(query).into_iter().map(|id| (id, 0)).collect(),
            (_, None) => tree.children(self.folder).into_iter().map(|id| (id, 0)).collect(),
        };
        let (columns, cell, gap) = match view {
            View::Grid => {
                let (columns, gap) = (PartCardSize::Medium.columns_in(width), PartCardSize::gap());
                (columns, vec2((width - gap * (columns - 1) as f32) / columns as f32, PartCardSize::Medium.height()), vec2(gap, t.space_10))
            }
            View::Tree => (1, vec2(width, ui_kit::TREE_ROW_HEIGHT), Vec2::ZERO),
            View::Compact => (1, vec2(width, t.control_height + t.space_2), Vec2::ZERO),
            View::Large => (1, vec2(width, LARGE_ROW), vec2(0.0, t.space_6)),
        };
        // One cell and the gap after it: the pitch of the columns and the rows.
        let pitch = cell + gap;
        let height = rows.len().div_ceil(columns) as f32 * pitch.y;
        let place = |(i, (id, depth)): (usize, (NodeId, usize))| {
            let at = vec2((i % columns) as f32 * pitch.x, (i / columns) as f32 * pitch.y);
            Place { id, depth, rect: Rect::from_min_size(at.to_pos2(), cell) }
        };
        (rows.into_iter().enumerate().map(place).collect(), height)
    }

    /// Make the projects from the preferences: a project whose settings did not change keeps its
    /// source and what it read.
    fn load(&mut self, app: &SolveApp, now: f64) {
        let context = source::SourceContext::from_app(app);
        let active = self.project().map(|p| p.config.id.clone());
        let mut old: Vec<Project> = std::mem::take(&mut self.projects);
        for config in &app.preferences.hub_projects {
            let kept = old.iter().position(|p| p.config.id == config.id && p.config.source == config.source && p.config.settings == config.settings);
            let project = match kept {
                Some(i) => {
                    let mut project = old.swap_remove(i);
                    project.config = config.clone();
                    project
                }
                None => Project::new(config.clone(), &context),
            };
            self.projects.push(project);
        }
        let found = active.and_then(|id| self.projects.iter().position(|p| p.config.id == id));
        if found != Some(self.active) {
            (self.active, self.folder, self.selected, self.details, self.deleting, self.edit) = (found.unwrap_or(0), None, None, None, None, None);
            self.unfolded.clear();
        }
        self.carried = self.carried.take().filter(|c| c.project < self.projects.len());
        self.loaded = true;
        if let Some(project) = self.projects.get_mut(self.active)
            && !project.scanned
        {
            project.scan(now);
        }
    }

    /// Take in what the workers finished: projects read, changes made, a design added.
    fn collect(&mut self, app: &mut SolveApp, now: f64) {
        if let Some(change) = &self.change {
            let result = match change.done.try_recv() {
                Err(TryRecvError::Empty) => None,
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err(SourceError::Io(tr!("hub.change_failed").to_string()))),
            };
            if let Some(result) = result {
                let project = change.project;
                self.change = None;
                let made = result.unwrap_or_else(|error| {
                    app.set_status(error.to_string(), true);
                    None
                });
                self.rescan(project, made, now);
                self.start_change();
            }
        }
        for i in 0..self.projects.len() {
            let Some(project) = self.projects.get_mut(i) else { continue };
            let Some(scanning) = &project.scanning else { continue };
            let read = match scanning.try_recv() {
                Err(TryRecvError::Empty) => continue,
                Ok(read) => read,
                Err(TryRecvError::Disconnected) => Err(SourceError::Io(tr!("hub.read_failed").to_string())),
            };
            project.scanning = None;
            project.scanned = true;
            match read {
                Ok(tree) => {
                    project.error = None;
                    let old = std::mem::replace(&mut project.tree, tree);
                    let point_out = project.point_out.take();
                    if i == self.active {
                        self.follow(&old, now);
                        let made = point_out.and_then(|location| self.tree().and_then(|t| t.at(&location)));
                        if let Some(id) = made {
                            self.point_out(id, now);
                        }
                    }
                }
                Err(error) => project.error = Some(error.to_string()),
            }
        }
        if let Some((project, path, since)) = &self.adding
            && (path.exists() || now - since > WAIT_S)
        {
            let project = *project;
            let root = self.projects.get(project).and_then(Project::local_root);
            let location = root.and_then(|root| Some(relative(path.strip_prefix(root).ok()?)));
            self.adding = None;
            self.rescan(project, location, now);
        }
    }

    /// Read `project` again now, and point out `location` once it is read.
    fn rescan(&mut self, project: usize, location: Option<String>, now: f64) {
        if let Some(project) = self.projects.get_mut(project) {
            project.point_out = location;
            project.scanning = None;
            project.scan(now);
        }
    }

    /// The active project was read again: what the panel holds by id follows its file to its new
    /// id, and what is gone is let go.
    fn follow(&mut self, old: &Tree, now: f64) {
        let Some(new) = self.projects.get(self.active).map(|p| &p.tree) else { return };
        let map = |id: NodeId| old.node(id).and_then(|n| new.at(&n.location));
        self.folder = self.folder.and_then(map);
        self.selected = self.selected.and_then(map);
        self.unfolded = self.unfolded.iter().filter_map(|id| map(*id)).collect();
        self.flash = self.flash.and_then(|(id, at)| Some((map(id)?, at)));
        self.deleting = self.deleting.and_then(map);
        self.details = self.details.take().and_then(|d| Some(details::Details { node: map(d.node)?, tab: d.tab }));
        self.edit = self.edit.take().filter(|e| e.node.is_none_or(|id| map(id).is_some())).map(|mut e| {
            e.node = e.node.and_then(map);
            e
        });
        self.places = self.places.iter().filter_map(|(id, rect)| Some((map(*id)?, *rect))).collect();
        self.rearrange(now);
    }

    /// Synchronise the projects whose time has come.
    fn tick(&mut self, hub_mode: config::SyncMode, now: f64) {
        for project in &mut self.projects {
            let Some(every) = project.config.sync_mode(hub_mode).seconds() else { continue };
            if project.scanning.is_none() && project.last_scan.is_some_and(|at| now - at >= every) {
                project.scan(now);
            }
        }
    }

    /// Read every project again: the header's button.
    fn synchronise(&mut self, now: f64) {
        for project in &mut self.projects {
            project.scan(now);
        }
    }

    /// The picture of the file at `path`, asked for when it is not there yet.
    fn picture(&mut self, path: &Path, modified: Option<std::time::SystemTime>) -> Option<ui_kit::PreviewArt> {
        match self.pictures.get(path) {
            Some((when, picture)) if *when == modified => picture.as_ref().map(|p| p.art()),
            _ => {
                self.pictures.insert(path.to_path_buf(), (modified, None));
                self.picture_queue.push(path.to_path_buf());
                None
            }
        }
    }

    /// Draw the pictures asked for on a worker, and take in those it drew.
    fn draw_pictures(&mut self, ctx: &egui::Context) {
        if let Some(picturing) = &self.picturing {
            match picturing.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(drawn) => {
                    for (path, image) in drawn {
                        let textures = image.map(|i| Arc::new(ui_kit::PreviewTextures::load(ctx, &format!("hub:{}", path.display()), i)));
                        if let Some(entry) = self.pictures.get_mut(&path) {
                            entry.1 = textures;
                        }
                    }
                    ctx.request_repaint();
                }
                Err(TryRecvError::Disconnected) => {}
            }
            self.picturing = None;
        }
        if self.picture_queue.is_empty() {
            return;
        }
        let queue = std::mem::take(&mut self.picture_queue);
        self.picturing = Some(work("hub pictures", move || queue.into_iter().map(|path| (path.clone(), draw_picture(&path))).collect()));
    }
}

/// A relative path as a source's location: its parts joined by `/`.
fn relative(path: &Path) -> String {
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// A file's picture: the one it keeps, or one drawn by opening it.
fn draw_picture(path: &Path) -> Option<ui_kit::PreviewImage> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        crate::home::part_picture(&path.to_string_lossy())
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = path;
        None
    }
}

/// The tree's rows under `parent`: each node with its depth, unfolded folders followed by their own.
fn unfold(tree: &Tree, parent: Option<NodeId>, depth: usize, open: &HashSet<NodeId>, rows: &mut Vec<(NodeId, usize)>) {
    for id in tree.children(parent) {
        rows.push((id, depth));
        if open.contains(&id) {
            unfold(tree, Some(id), depth + 1, open, rows);
        }
    }
}

/// Add the folder `folder` to the hub as a project named `name` (a parts library just installed
/// from the Workshop), unless a project reads it already, and show the hub.
pub fn add_folder_project(app: &mut SolveApp, name: &str, folder: &str) {
    let live: Vec<String> = app.hub.projects.iter().map(|p| p.config.id.clone()).collect();
    let projects = &mut app.preferences.hub_projects;
    let same = |p: &ProjectConfig| p.source == "folder" && p.setting("path") == folder;
    if !projects.iter().any(same) {
        let id = config::fresh_id_beside(projects, &live.iter().map(String::as_str).collect::<Vec<_>>());
        let settings = std::iter::once(("path".to_string(), folder.to_string())).collect();
        projects.push(ProjectConfig { id, name: name.to_string(), source: "folder".into(), settings, sync: None });
        app.hub.reload = true;
    }
    app.hub.open = true;
}

fn search_id() -> Id {
    Id::unique("sc_hub_search")
}

fn name_id() -> Id {
    Id::unique("sc_hub_name")
}

/// Esc while one of the panel's fields has the focus, or its card, question or a window of its own
/// is open, is the panel's: no tool is cancelled.
pub(crate) fn takes_esc(hub: &HubState, ctx: &egui::Context) -> bool {
    let field = ctx.memory(|m| m.has_focus(search_id()) || m.has_focus(name_id()));
    let open = hub.details.is_some() || hub.deleting.is_some() || hub.settings.is_some() || hub.transfer.is_some();
    (field || open) && ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

fn animated(ctx: &egui::Context) -> bool {
    ctx.global_style().animation_time > 0.0
}

/// How far open a band of the panel (or the panel itself) is, 0 to 1.
fn opened(ctx: &egui::Context, key: &str, open: bool) -> f32 {
    let time = if animated(ctx) { OPEN_S } else { 0.0 };
    ctx.animate_bool_with_time_and_easing(Id::unique(("sc_hub", key)), open, time, egui::emath::easing::cubic_out)
}

/// The panel, taking its room from `ui`'s left before the page or workspace is laid out, and the
/// windows it opens.
pub(crate) fn show(app: &mut SolveApp, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    // The panel's state leaves the app while it runs, which reads the app for its services.
    let mut hub = std::mem::take(&mut app.hub);
    // A script's choice of project or refresh needs the projects too, with the panel closed.
    let asked = hub.show_project.is_some() || hub.refresh_all;
    if ((hub.open || asked) && !hub.loaded) || hub.reload {
        hub.reload = false;
        hub.load(app, now);
    }
    if let Some(id) = hub.show_project.take()
        && let Some(i) = hub.projects.iter().position(|p| p.config.id == id)
    {
        hub.switch(i, now);
    }
    if std::mem::take(&mut hub.refresh_all) {
        hub.synchronise(now);
    }
    hub.collect(app, now);
    hub.tick(app.preferences.hub_sync, now);
    finish_opening(app, &mut hub, &ctx);
    draw_after_opening(app, &mut hub, now);
    let progress = opened(&ctx, "open", hub.open);
    if progress > 0.0 {
        panel(app, &mut hub, ui, progress, now);
    } else {
        (hub.details, hub.deleting, hub.shown) = (None, None, None);
        // Pictures drawn after the panel closed are taken in, so the worker's end is seen.
        hub.draw_pictures(&ctx);
    }
    settings::show(app, &mut hub, &ctx);
    if hub.transfer.is_some() {
        transfer::show(app, &mut hub.transfer, &ctx);
        rescan_after_transfer(&mut hub, now);
    }
    let busy = hub.projects.iter().any(|p| p.scanning.is_some())
        || hub.change.is_some()
        || hub.opening.is_some()
        || hub.picturing.is_some()
        || hub.adding.is_some()
        || hub.draw_after.is_some()
        || hub.transfer.is_some();
    let auto = hub.projects.iter().any(|p| p.config.sync_mode(app.preferences.hub_sync).seconds().is_some());
    let moving = progress > 0.0 && (hub.motion.is_some() || hub.flash.is_some());
    app.preferences.hub_open = hub.open;
    app.hub = hub;
    if busy || moving {
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
    } else if auto {
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
}

/// A copy into another project wrote its files: read the project it went to again.
fn rescan_after_transfer(hub: &mut HubState, now: f64) {
    let Some((project, first)) = hub.transfer.as_mut().and_then(transfer::Transfer::take_written) else { return };
    if let Some(i) = hub.projects.iter().position(|p| p.config.id == project) {
        hub.rescan(i, first, now);
    }
}

fn panel(app: &mut SolveApp, hub: &mut HubState, ui: &mut Ui, progress: f32, now: f64) {
    let ctx = ui.ctx().clone();
    let t = Tokens::get();
    let room = (ui.available_width() * 0.6).max(1.0);
    let full = hub.width.unwrap_or(WIDTH).min(room);
    let container = Container::new(&ctx, Surface::ApplicationBar);
    let edge = container.edge("sc_hub", Edge::Left);
    // While it slides, the panel's width follows the slide; once open, its edge is the stock one,
    // dragged to change the width.
    let settled = progress >= 1.0;
    let panel = if settled {
        edge.resizable(true).default_size(full).size_range(MIN_WIDTH.min(room)..=MAX_WIDTH.min(room))
    } else {
        edge.resizable(false).exact_size((full * progress).max(1.0))
    };
    hub.draw_pictures(&ctx);
    container.show_edge(ui, panel, container.edge_frame(t.panel), |ui| {
        let outer = ui.max_rect();
        ui.expand_to_include_rect(outer);
        // The body keeps its width and slides in with the panel's edge.
        let body = Rect::from_min_max(pos2(outer.right() - full, outer.top()), outer.max);
        let mut inner = ui.new_child(UiBuilder::new().id_salt("sc_hub_body").max_rect(body));
        inner.set_clip_rect(outer.intersect(ui.clip_rect()));
        crate::scenario::publish_rect("hub:panel", outer);
        hub.shown = Some(outer);
        contents(app, hub, &mut inner, body, now);
        if settled {
            hub.width = Some(outer.width());
        }
    });
    confirm_delete(hub, &ctx);
}

/// A band `height` tall cut from the top of `rest`, as a Ui of its own clipped to it.
fn band(ui: &mut Ui, rest: &mut Rect, height: f32, salt: &str) -> Ui {
    let rect = Rect::from_min_size(rest.min, vec2(rest.width(), height.min(rest.height()).max(0.0)));
    rest.min.y = rect.bottom();
    let mut band = ui.new_child(UiBuilder::new().id_salt(salt).max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    band.set_clip_rect(rect.expand2(vec2(4.0, 0.0)).intersect(ui.clip_rect()));
    band
}

fn contents(app: &mut SolveApp, hub: &mut HubState, ui: &mut Ui, body: Rect, now: f64) {
    let t = Tokens::get();
    let ctx = ui.ctx().clone();
    let mut rest = body;
    if header(hub, &mut band(ui, &mut rest, HEADER, "header"), now) {
        settings::open(app, hub);
        // The window is drawn after the panel: the next frame shows it, without waiting for input.
        ctx.request_repaint();
    }
    let foot = Rect::from_min_max(pos2(body.left(), body.bottom() - FOOTER), body.max);
    footer(app, hub, ui, foot);
    rest.max.y = foot.top();
    rest = rest.shrink2(vec2(t.space_12, 0.0));

    if hub.projects.is_empty() {
        rest.min.y += t.space_12;
        let mut list = ui.new_child(UiBuilder::new().id_salt("no_project").max_rect(rest).layout(egui::Layout::top_down(egui::Align::Min)));
        ui_kit::empty_box(&mut list, "hub_no_project", tr!("hub.no_project_short"));
        list.add_space(t.space_6);
        ui_kit::text(&mut list, tr!("hub.no_project"), ui_kit::Text::Report("hub:no_project", false));
        list.add_space(t.space_8);
        let add = ui_kit::button(&mut list, tr!("hub.add_project"), ui_kit::Button::Primary);
        crate::scenario::publish_target("hub:add_project", add.rect);
        if add.clicked() {
            settings::open(app, hub);
            ctx.request_repaint();
        }
        return;
    }

    let searching = opened(&ctx, "search", hub.searching);
    if searching > 0.0 {
        let mut row = band(ui, &mut rest, (t.control_height + t.space_12) * searching, "search");
        row.set_opacity(searching);
        search(hub, &mut row, now);
    }
    let mut row = band(ui, &mut rest, t.control_height + t.space_14, "actions");
    ui_kit::scope(&mut row, |ui| actions(app, hub, ui, now));
    path(hub, &mut band(ui, &mut rest, t.control_height + t.space_6, "path"), now);
    let new = hub.edit.as_ref().filter(|e| e.node.is_none());
    let error = new.is_some_and(|e| e.error.is_some());
    let naming = opened(&ctx, "naming", new.is_some());
    if naming > 0.0 {
        let height = t.control_height + t.space_10 + if error { t.font_small + t.space_6 } else { 0.0 };
        let mut row = band(ui, &mut rest, height * naming, "naming");
        row.set_opacity(naming);
        new_folder(hub, &mut row);
    }
    let carrying = opened(&ctx, "carrying", hub.carried.is_some());
    if carrying > 0.0 {
        let mut row = band(ui, &mut rest, (t.control_height + t.space_14) * carrying, "carried");
        row.set_opacity(carrying);
        carried(hub, &mut row);
    }
    rest.min.y = (rest.min.y + t.space_4).min(rest.max.y);
    // The scroll bar runs in the panel's margin, so the items line up with the controls above.
    let mut list = ui.new_child(UiBuilder::new().id_salt("list").max_rect(rest.with_max_x(rest.max.x + items::SCROLL_BAR)));
    if let Some(error) = hub.project().and_then(|p| p.error.clone()) {
        unreadable(hub, &mut list, &error, now);
        return;
    }
    match items::show(app, hub, &mut list, now) {
        Some(Act::Show(folder)) => hub.show_folder(folder, now),
        Some(Act::Fold(id)) => {
            hub.rearrange(now);
            if !hub.unfolded.remove(&id) {
                hub.unfolded.insert(id);
            }
        }
        Some(Act::Select(id)) => hub.selected = Some(id),
        Some(Act::Open(id)) => fetch(hub, id, Purpose::Open),
        Some(Act::Insert(id)) => fetch(hub, id, Purpose::Insert),
        Some(Act::CreateDrawing(id)) => fetch(hub, id, Purpose::Draw),
        Some(Act::Details(id)) => {
            let shown = hub.details.take().is_some_and(|d| d.node == id);
            hub.selected = Some(id);
            hub.details = (!shown).then(|| details::Details { node: id, tab: details::Tab::default() });
        }
        Some(Act::Carry(id, moving)) => {
            let node = hub.tree().and_then(|t| t.node(id));
            hub.carried =
                node.map(|n| Carried { project: hub.active, location: n.location.clone(), name: n.name.clone(), folder: n.is_folder(), moving });
        }
        Some(Act::Delete(id)) => hub.deleting = Some(id),
        Some(Act::Rename(id)) => {
            let text = hub.tree().and_then(|t| t.node(id)).map(|n| n.name.clone()).unwrap_or_default();
            hub.selected = Some(id);
            hub.edit = Some(Edit { node: Some(id), text, error: None, focused: false });
        }
        None => {}
    }
}

/// The project could not be read: why, and a button to try again.
fn unreadable(hub: &mut HubState, ui: &mut Ui, error: &str, now: f64) {
    let t = Tokens::get();
    ui.add_space(t.space_8);
    ui_kit::empty_box(ui, "hub_unreadable", error);
    ui.add_space(t.space_6);
    let again = ui_kit::button(ui, tr!("hub.try_again"), ui_kit::Button::Normal);
    crate::scenario::publish_target("hub:try_again", again.rect);
    if again.clicked()
        && let Some(project) = hub.projects.get_mut(hub.active)
    {
        project.scan(now);
    }
}

/// The project's name, a menu of the others; synchronise, search, settings and close. `true` when
/// the settings were asked for.
fn header(hub: &mut HubState, ui: &mut Ui, now: f64) -> bool {
    let t = Tokens::get();
    let rect = ui.max_rect();
    ui.painter().rect_filled(rect, 0, t.panel_header);
    t.secondary_hline(ui.painter(), rect.x_range(), rect.bottom() - 0.5, t.border);
    let side = t.form_close_size;
    let button =
        |n: f32| Rect::from_center_size(pos2(rect.right() - t.space_12 - side * (n + 0.5) - t.space_2 * n, rect.center().y), Vec2::splat(side));
    let mut settings = false;

    if ui_kit::icon_button_at(ui, button(0.0), "close", tr!("hub.close")).clicked() {
        hub.open = false;
    }
    crate::scenario::publish_target("hub:close", button(0.0));
    if ui_kit::icon_button_colored(ui, button(1.0), "settings", tr!("hub.settings"), hub.settings.is_some().then_some(t.accent)).clicked() {
        settings = true;
    }
    crate::scenario::publish_target("hub:settings", button(1.0));
    if ui_kit::icon_button_colored(ui, button(2.0), "zoom", tr!("hub.search"), hub.searching.then_some(t.accent)).clicked() {
        hub.searching = !hub.searching;
        hub.rearrange(now);
        hub.focus_search = hub.searching;
    }
    crate::scenario::publish_target("hub:search_toggle", button(2.0));
    // While the project is read, the button gives way to the kit's spinner.
    if hub.project().is_some_and(|p| p.scanning.is_some()) {
        let spin = Rect::from_center_size(button(3.0).center(), Vec2::splat(t.space_14));
        egui::Spinner::new().size(t.space_14).color(t.accent).paint_at(ui, spin);
    } else if ui_kit::icon_button_at(ui, button(3.0), "refresh", tr!("hub.sync")).clicked() {
        hub.synchronise(now);
    }
    crate::scenario::publish_target("hub:sync", button(3.0));

    let left = rect.left() + t.space_12;
    let title = Rect::from_min_max(pos2(left, rect.top()), pos2(button(3.0).left() - t.space_8, rect.bottom()));
    let mut row = ui.new_child(UiBuilder::new().id_salt("sc_hub_title").max_rect(title).layout(egui::Layout::left_to_right(egui::Align::Center)));
    let accent = crate::workspace::tab_accent(&t, "MODEL");
    let name = if hub.projects.is_empty() { tr!("hub.title").to_string() } else { hub.name().to_string() };
    let response = ui_kit::folder_button(&mut row, &name, title.width(), accent);
    crate::scenario::publish_target("hub:switch", response.rect);
    let entry = |(i, p): (usize, &Project)| {
        let id = format!("hub:to:{i}");
        let icon = source::source_type(&p.config.source).map_or("hub", |t| t.icon());
        Item::action(&id, &p.config.name, icon).checked(i == hub.active).alias(&id)
    };
    let mut entries: Vec<Item> = hub.projects.iter().enumerate().map(entry).collect();
    entries.extend([Item::sep(), Item::action("hub:manage", tr!("hub.manage_projects"), "settings").alias("hub:manage")]);
    if let Some(picked) = Menu::button_items_filled(&response, &entries, t.panel_header) {
        if picked.id == "hub:manage" {
            settings = true;
        } else if let Some(i) = hub.projects.iter().enumerate().position(|(i, _)| picked.id == format!("hub:to:{i}")) {
            hub.switch(i, now);
        }
    }
    response.backing_on_hover_text(tr!("hub.switch"));
    settings
}

fn search(hub: &mut HubState, ui: &mut Ui, now: f64) {
    let before = hub.query.clone();
    let response = ui_kit::search_field(ui, search_id(), &mut hub.query, tr!("hub.search_hint"));
    crate::scenario::publish_target("hub:search", response.rect);
    if std::mem::take(&mut hub.focus_search) {
        response.request_focus();
    }
    if hub.query != before {
        hub.rearrange(now);
    }
    if (response.has_focus() || response.lost_focus()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        hub.rearrange(now);
        if hub.query.is_empty() {
            hub.searching = false;
        } else {
            hub.query.clear();
            response.request_focus();
        }
    }
}

/// Why Add can't put a file in the folder shown; `None` when it can.
fn no_add(hub: &HubState) -> Option<&'static str> {
    if !hub.caps().write {
        Some(tr!("hub.read_only"))
    } else if hub.project().and_then(Project::local_root).is_none() {
        Some(tr!("hub.add_not_here"))
    } else {
        None
    }
}

/// Add, New folder and the view.
fn actions(app: &mut SolveApp, hub: &mut HubState, ui: &mut Ui, now: f64) {
    let t = Tokens::get();
    ui.spacing_mut().item_spacing.x = t.space_6;
    add_menu(app, hub, ui, now);
    let write = hub.caps().write;
    let new = ui_kit::button(ui, tr!("hub.new_folder"), ui_kit::Button::Enabled(write));
    crate::scenario::publish_target("hub:new_folder", new.rect);
    if new.clicked() && write {
        hub.edit = Some(Edit { node: None, text: String::new(), error: None, focused: false });
    }
    let rect = ui.max_rect();
    let width = 4.0 * (t.control_height + t.space_4);
    let place = Rect::from_center_size(pos2(rect.right() - width / 2.0, rect.center().y), vec2(width, t.control_height));
    let mut views = ui.new_child(UiBuilder::new().id_salt("views").max_rect(place).layout(egui::Layout::top_down(egui::Align::Min)));
    let mut picked = View::ALL.iter().position(|v| *v == hub.view).unwrap_or(0);
    let labels = [tr!("hub.view_large"), tr!("hub.view_compact"), tr!("hub.view_grid"), tr!("hub.view_tree")];
    let segments = ui_kit::Segments {
        compact: true,
        targets: &["hub:view_large", "hub:view_compact", "hub:view_grid", "hub:view_tree"],
        glyphs: Some(&view_icon),
        ..Default::default()
    };
    if ui_kit::segmented(&mut views, &mut picked, &labels, segments)
        && let Some(view) = View::ALL.get(picked)
    {
        hub.rearrange(now);
        hub.view = *view;
        let above = hub.tree().map(|t| t.path(hub.folder)).unwrap_or_default();
        hub.unfolded.extend(above);
    }
}

/// What Add makes in the folder shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Adding {
    /// A new design of this kind, saved there at once.
    New(NewKind),
    /// A drawing file of the design selected, beside it.
    Drawing,
    /// A copy of a SolidCraft file from elsewhere.
    SolidCraft,
    /// A copy of a file of another program (STEP, meshes…).
    Foreign,
}

/// The kinds of new design, as Home offers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewKind {
    Unified,
    Part,
    Assembly,
}

impl Adding {
    const ALL: [(&'static str, Adding); 6] = [
        ("hub:add:design", Adding::New(NewKind::Unified)),
        ("hub:add:part", Adding::New(NewKind::Part)),
        ("hub:add:assembly", Adding::New(NewKind::Assembly)),
        ("hub:add:drawing", Adding::Drawing),
        ("hub:add:solidcraft", Adding::SolidCraft),
        ("hub:add:foreign", Adding::Foreign),
    ];

    fn label(self) -> &'static str {
        match self {
            Adding::New(NewKind::Unified) => tr!("hub.add_design"),
            Adding::New(NewKind::Part) => tr!("hub.add_part"),
            Adding::New(NewKind::Assembly) => tr!("hub.add_assembly"),
            Adding::Drawing => tr!("hub.add_drawing"),
            Adding::SolidCraft => tr!("hub.add_solidcraft"),
            Adding::Foreign => tr!("hub.add_foreign"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Adding::New(NewKind::Unified) => "new",
            Adding::New(NewKind::Part) => "box",
            Adding::New(NewKind::Assembly) => "component",
            Adding::Drawing => "drawing_base_view",
            Adding::SolidCraft => "open",
            Adding::Foreign => "import",
        }
    }
}

/// The local file of the design selected in the hub, the one a new drawing draws.
fn selected_design(hub: &HubState) -> Option<PathBuf> {
    let node = hub.tree()?.node(hub.selected?)?;
    matches!(node.kind, tree::Kind::Design { .. }).then_some(())?;
    hub.project()?.local_path(&node.location)
}

/// "+ Add": a menu of the new files and the imports the folder shown can take.
fn add_menu(app: &mut SolveApp, hub: &mut HubState, ui: &mut Ui, now: f64) {
    let refused = no_add(hub);
    let add = ui_kit::button(ui, tr!("hub.add"), if refused.is_none() { ui_kit::Button::Primary } else { ui_kit::Button::Enabled(false) });
    crate::scenario::publish_target("hub:add", add.rect);
    let design = selected_design(hub);
    let mut items = Vec::new();
    for (id, adding) in Adding::ALL {
        if adding == Adding::SolidCraft {
            items.push(Item::sep());
        }
        let mut item = Item::action(id, adding.label(), adding.icon()).alias(id);
        if adding == Adding::Drawing && design.is_none() {
            item = item.off_because(Some(tr!("hub.add_drawing_needs_design").to_string()));
        }
        items.push(item);
    }
    let picked = if refused.is_none() { Menu::button_items(&add, &items) } else { None };
    add.backing_on_hover_text(refused.unwrap_or(tr!("hub.add_tip")));
    if let Some(adding) = picked.and_then(|item| Adding::ALL.iter().find(|(id, _)| *id == item.id).map(|(_, a)| *a)) {
        make(app, hub, adding, design, now);
    }
}

/// Make what Add was asked for in the folder shown.
pub(crate) fn make(app: &mut SolveApp, hub: &mut HubState, adding: Adding, design: Option<PathBuf>, now: f64) {
    match adding {
        Adding::New(kind) => new_design(app, hub, kind, now),
        Adding::Drawing => {
            let Some(design) = design else { return };
            let design = design.to_string_lossy().into_owned();
            let drawing = crate::new_linked::drawing_file_for(&design, false);
            app.home.open = false;
            crate::new_linked::make_drawing_file(app, &design);
            hub.adding = Some((hub.active, PathBuf::from(drawing), now));
        }
        Adding::SolidCraft => {
            if !app.file_picker_busy() {
                app.pick_open_for(&solidcraft_engine::io::DESIGN_EXTS, |app, path| {
                    if let Some(path) = path {
                        app.hub.import_file(PathBuf::from(path));
                    }
                });
            }
        }
        Adding::Foreign => {
            if !app.file_picker_busy() {
                app.pick_open_for(&solidcraft_engine::io::formats::import_extensions(true), |app, path| {
                    if let Some(path) = path {
                        app.hub.import_file(PathBuf::from(path));
                    }
                });
            }
        }
    }
}

/// Start a new design of `kind` and save it at once in the folder shown, under a free name: it is
/// kept there from then on.
fn new_design(app: &mut SolveApp, hub: &mut HubState, kind: NewKind, now: f64) {
    let Some(project) = hub.project() else { return };
    let folder = match project.tree.location_of(hub.folder) {
        Some(location) => project.local_path(location),
        None => project.local_root(),
    };
    let Some(folder) = folder else { return };
    app.home.open = false;
    let (stem, extension) = match kind {
        NewKind::Unified => {
            crate::documents::new_design(app);
            (tr!("hub.new_design_name"), solidcraft_engine::io::DESIGN_EXT)
        }
        NewKind::Part => {
            crate::new_linked::new_part(app);
            (tr!("hub.new_part_name"), solidcraft_engine::io::PART_EXT)
        }
        NewKind::Assembly => {
            crate::new_linked::new_assembly(app);
            (tr!("hub.new_assembly_name"), solidcraft_engine::io::ASSEMBLY_EXT)
        }
    };
    let Some(project) = hub.project() else { return };
    let tree = &project.tree;
    let taken = |name: &str| tree.children(hub.folder).iter().any(|id| tree.node(*id).is_some_and(|n| n.name.eq_ignore_ascii_case(name)));
    let mut name = stem.to_string();
    let mut n = 2;
    while (taken(&name) || folder.join(format!("{name}.{extension}")).exists()) && n < 1000 {
        name = format!("{stem} {n}");
        n += 1;
    }
    let path = folder.join(format!("{name}.{extension}"));
    let mut params = crate::toolbar::provenance_params(app);
    params["path"] = json!(path.to_string_lossy());
    if crate::save_job::start(app, "file.save_as", params) {
        hub.adding = Some((hub.active, path, now));
    }
}

/// A view's symbol from the icon set: large list, compact list, grid or tree.
fn view_icon(painter: &egui::Painter, rect: Rect, view: usize, ink: Color32) {
    const ICONS: [&str; 4] = ["view_list", "view_compact", "grid", "view_tree"];
    let side = Tokens::get().space_14;
    if let Some(icon) = ICONS.get(view) {
        crate::icons::paint_ink(painter, Rect::from_center_size(rect.center(), Vec2::splat(side)), icon, ink);
    }
}

/// The way from the top of the project to the folder shown, each level a click away; what a
/// search found, while there is one.
fn path(hub: &mut HubState, ui: &mut Ui, now: f64) {
    let t = Tokens::get();
    let Some(tree) = hub.tree() else { return };
    if let Some(query) = hub.query() {
        let n = tree.search(query).len();
        let name = hub.name();
        let found = if n == 1 { tr!("hub.found_one", hub = name) } else { tr!("hub.found", n = &n.to_string(), hub = name) };
        ui.label(egui::RichText::new(found).size(t.font_small).color(t.text_dim));
        return;
    }
    let ids = tree.path(hub.folder);
    let names: Vec<String> = ids.iter().filter_map(|id| tree.node(*id).map(|n| n.name.clone())).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    match ui_kit::breadcrumbs(ui, "hub:path", tr!("hub.top"), &names) {
        Some(Crumb::Top) => hub.show_folder(None, now),
        Some(Crumb::Level(i)) => {
            if let Some(id) = ids.get(i).copied().filter(|id| hub.folder != Some(*id)) {
                hub.show_folder(Some(id), now);
            }
        }
        None => {}
    }
}

/// A field for the name being typed, in `rect`. Enter keeps it, Esc gives it up, and so does a
/// click elsewhere when the name can't be kept.
fn name_field(hub: &mut HubState, ui: &mut Ui, rect: Rect, hint: &str) {
    let Some(edit) = &mut hub.edit else { return };
    let mut field = ui.new_child(UiBuilder::new().id_salt("sc_hub_name_field").max_rect(rect));
    let before = edit.text.clone();
    let response = ui_kit::bounded_cell_editor(&mut field, name_id(), &mut edit.text, hint, edit.error.is_some(), tree::MAX_NAME);
    crate::scenario::publish_target("hub:name", response.rect);
    if !edit.focused {
        edit.focused = true;
        response.request_focus();
        return;
    }
    if edit.text != before {
        edit.error = None;
    }
    if (response.has_focus() || response.lost_focus()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        hub.edit = None;
    } else if response.lost_focus() && !hub.commit() {
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            response.request_focus();
        } else {
            hub.edit = None;
        }
    }
}

fn new_folder(hub: &mut HubState, ui: &mut Ui) {
    let t = Tokens::get();
    let rect = ui.max_rect();
    let line = Rect::from_min_size(rect.min + vec2(0.0, t.space_4), vec2(rect.width(), t.control_height));
    let icon = Rect::from_center_size(pos2(line.left() + t.space_12, line.center().y), Vec2::splat(t.space_16));
    crate::icons::paint_ink(ui.painter(), icon, "folder", t.accent);
    // The band is closing: its name is kept or given up already.
    let Some(error) = hub.edit.as_ref().filter(|e| e.node.is_none()).map(|e| e.error) else { return };
    let left = icon.right() + t.space_8;
    if let Some(error) = error {
        let at = pos2(left, line.bottom() + t.space_4);
        ui.painter().text(at, Align2::LEFT_TOP, name_error(error), FontId::proportional(t.font_small), t.form_error);
    }
    name_field(hub, ui, line.with_min_x(left), tr!("hub.folder_name"));
}

fn name_error(error: NameError) -> &'static str {
    match error {
        NameError::Empty => tr!("hub.name_empty"),
        NameError::Taken => tr!("hub.name_taken"),
        NameError::Invalid => tr!("hub.name_invalid"),
        NameError::Hidden => tr!("hub.name_hidden"),
    }
}

/// How many files the project holds and how it is synchronised, or that it is being read, or that
/// it can't be.
fn footer(app: &SolveApp, hub: &HubState, ui: &mut Ui, rect: Rect) {
    let t = Tokens::get();
    ui.painter().rect_filled(rect, 0, t.panel_header);
    t.secondary_hline(ui.painter(), rect.x_range(), rect.top() + 0.5, t.border);
    let (tone, text) = match hub.project() {
        None => (ui_kit::StatusTone::Dim, tr!("hub.no_project_short").to_string()),
        Some(project) if project.scanning.is_some() || hub.change.is_some() => {
            // The bar runs along the footer's top edge, over its rule.
            let edge = Rect::from_min_size(rect.min, vec2(rect.width(), t.space_6));
            let mut bar = ui.new_child(UiBuilder::new().id_salt("sc_hub_sync_bar").max_rect(edge));
            let phase = (ui.input(|i| i.time) % 1.2 / 1.2) as f32;
            ui_kit::progress(&mut bar, "hub_sync", phase);
            (ui_kit::StatusTone::Dim, tr!("hub.syncing").to_string())
        }
        Some(project) if project.error.is_some() => (ui_kit::StatusTone::Warning, tr!("hub.unreachable").to_string()),
        Some(project) if project.tree.unread > 0 => (ui_kit::StatusTone::Warning, tr!("hub.read_partly", n = &project.tree.unread.to_string())),
        Some(project) => {
            let files = project.tree.nodes.iter().filter(|n| !n.is_folder()).count();
            let count = if files == 1 { tr!("hub.files_one").to_string() } else { tr!("hub.files", n = &files.to_string()) };
            let text = match project.config.sync_mode(app.preferences.hub_sync) {
                config::SyncMode::Manual => count,
                config::SyncMode::Auto(every) => tr!("hub.files_auto", files = &count, every = every.label()),
            };
            (ui_kit::StatusTone::Dim, text)
        }
    };
    let line = rect.shrink2(vec2(t.space_12, 0.0));
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut band = ui.new_child(UiBuilder::new().id_salt("sc_hub_footer").max_rect(line).layout(layout));
    ui_kit::status_line(&mut band, &text, tone);
    crate::scenario::publish_rect("hub:status", rect);
}

/// Ask the source to make `id` ready to open, draw or insert, on a worker thread.
fn fetch(hub: &mut HubState, id: NodeId, purpose: Purpose) {
    let Some(project) = hub.project() else { return };
    let (Some(node), Some(source)) = (project.tree.node(id), project.source()) else { return };
    if node.is_folder() || hub.opening.is_some() {
        return;
    }
    let (location, name) = (node.location.clone(), node.name.clone());
    let asked = location.clone();
    let fetched = work("hub fetch", move || source.fetch(&asked));
    hub.selected = Some(id);
    hub.opening = Some(Opening { location, name, purpose, fetched });
}

/// The file fetched: open, insert or draw it, or hand a Workshop item to the Workshop's question.
fn finish_opening(app: &mut SolveApp, hub: &mut HubState, ctx: &egui::Context) {
    let Some(opening) = &hub.opening else { return };
    let fetched = match opening.fetched.try_recv() {
        Err(TryRecvError::Empty) => return,
        Ok(fetched) => fetched,
        Err(TryRecvError::Disconnected) => Err(SourceError::Io(tr!("hub.read_failed").to_string())),
    };
    let Some(Opening { name, purpose, .. }) = hub.opening.take() else { return };
    let path = match fetched {
        Ok(Fetched::Local(path)) => path,
        Err(error) => {
            app.set_status(tr!("hub.cannot_open", name = &name, why = &error.to_string()), true);
            return;
        }
    };
    let shown = path.to_string_lossy().into_owned();
    match purpose {
        Purpose::Open => {
            app.open_chosen_file(&shown);
            app.home.open = false;
        }
        Purpose::Draw => {
            app.open_chosen_file(&shown);
            app.home.open = false;
            hub.draw_after = Some((shown, ctx.input(|i| i.time)));
        }
        Purpose::Insert => {
            if let Err(error) = insert(app, &path, cad_values::Vec3::ZERO) {
                app.set_status(error, true);
            }
        }
    }
}

/// Once the design opened to be drawn is the one shown, give it a drawing sheet with its views.
fn draw_after_opening(app: &mut SolveApp, hub: &mut HubState, now: f64) {
    let Some((path, since)) = &hub.draw_after else { return };
    if now - since > WAIT_S {
        hub.draw_after = None;
        return;
    }
    if !app.session.path.as_deref().is_some_and(|open| Path::new(open) == Path::new(path)) {
        return;
    }
    let stem = Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    hub.draw_after = None;
    let name = tr!("hub.drawing_name", name = &stem);
    if let Err(error) = app.run("drawing.create", json!({ "name": name, "standard_views": true })) {
        app.set_status(error, true);
    }
}

/// Put the file at `path` in the open design at `at` (mm): a design as a component (asking for
/// its configuration), a STEP or mesh file as an import. The user picked it in the hub, so a
/// design on a server share is the user's choice and its server is allowed, as Insert Design's
/// file dialog allows it.
pub(crate) fn insert(app: &mut SolveApp, path: &Path, at: cad_values::Vec3) -> Result<(), String> {
    let shown = path.to_string_lossy().to_string();
    let hosts: Vec<String> = solidcraft_engine::io::vfs::network_host(&shown).into_iter().collect();
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if solidcraft_engine::io::DESIGN_EXTS.contains(&ext.as_str()) {
        let name = path.file_stem().map_or_else(String::new, |s| s.to_string_lossy().to_string());
        let mut request = crate::file_load::Request::new(&shown, crate::file_load::Kind::InsertDesign);
        request.allow_hosts = hosts;
        request.options.insert("translate".into(), json!([at.x, at.y, at.z]));
        request.options.insert("reuse".into(), json!(true));
        request.choose_configuration = true;
        request.tab = Some(app.docs.active_tab());
        request.note = Some(tr!(app, "hub.inserted", name = &name));
        return crate::file_load::begin_request(app, request);
    }
    app.insert_path_async(&shown);
    Ok(())
}

/// What a file dragged out of the hub carries: the file on this computer, and its name.
#[derive(Clone, Debug)]
pub struct Dragged {
    pub path: PathBuf,
    pub name: String,
}

/// Where a file dropped at `pos` goes: the model point under it, else the ground plane there.
fn drop_point(app: &SolveApp, proj: &crate::viewport::Proj, pos: egui::Pos2) -> cad_values::Vec3 {
    use cad_values::Vec3;
    use solidcraft_engine::geom::prelude::*;
    for hit in crate::viewport::pick_3d(app, proj, pos) {
        if let crate::viewport::Hit::Face { point, .. } = hit {
            return point;
        }
    }
    let (origin, direction) = proj.ray(pos);
    let up = if app.cam.up == solidcraft_viewport::UpAxis::Y { Vec3::Y } else { Vec3::Z };
    cad_values::Plane::from_normal(Vec3::ZERO, up)
        .and_then(|ground| ground.intersect_ray(origin, direction))
        .filter(|p| proj.to_screen(*p).is_some())
        .unwrap_or(Vec3::ZERO)
}

/// The view: a file dragged from the hub and let go over it is inserted there. Gives where it will
/// land, for [`paint_drop`] once the model is drawn.
pub fn view_drop(app: &mut SolveApp, ui: &egui::Ui, rect: Rect, proj: &crate::viewport::Proj) -> Option<egui::Pos2> {
    let ctx = ui.ctx();
    let dragged = egui::DragAndDrop::payload::<Dragged>(ctx)?;
    drag_chip(ui, &dragged.name);
    // Over the view, not over the panel or a window lying over it: a row let go where it was
    // picked up inserts nothing.
    let over_panel = |p: &egui::Pos2| app.hub.shown.is_some_and(|r| r.contains(*p)) || crate::shell::covered(app, *p);
    let pos = ctx.pointer_hover_pos().filter(|p| rect.contains(*p) && !over_panel(p))?;
    let at = drop_point(app, proj, pos);
    if ctx.input(|i| i.pointer.primary_released())
        && let Some(dragged) = egui::DragAndDrop::take_payload::<Dragged>(ctx)
        && let Err(error) = insert(app, &dragged.path, at)
    {
        app.set_status(error, true);
    }
    proj.to_screen(at)
}

/// The mark where a dragged file will land.
pub fn paint_drop(painter: &egui::Painter, at: egui::Pos2) {
    let t = Tokens::get();
    painter.circle_stroke(at, t.space_6, egui::Stroke::new(2.0, crate::workspace::tab_accent(&t, "MODEL").color));
}

/// While a file is dragged: its name in a chip by the pointer, so it is clear what will be inserted.
fn drag_chip(ui: &egui::Ui, name: &str) {
    let Some(at) = ui.ctx().pointer_interact_pos() else { return };
    let t = Tokens::get();
    let container = Container::new(ui.ctx(), Surface::Popup);
    container.area(Id::unique("sc_hub_drag")).order(egui::Order::Tooltip).fixed_pos(at + vec2(t.space_14, t.space_10)).interactable(false).show(
        ui.ctx(),
        |ui| {
            container.tooltip_frame(ui.ctx()).show(ui, |ui| {
                ui.label(egui::RichText::new(name).color(t.form_ink).size(t.font_small));
            });
        },
    );
}

/// What is being copied or moved, and the button that puts it in the folder shown.
fn carried(hub: &mut HubState, ui: &mut Ui) {
    // Nothing is carried while the band closes.
    let Some(carried) = hub.carried.clone() else { return };
    let here = carried.project == hub.active;
    let why = if !hub.caps().write {
        Some(tr!("hub.read_only"))
    } else if carried.moving && !here {
        Some(tr!("hub.move_between_projects"))
    } else if here && carried.moving {
        let tree = hub.tree();
        match tree.and_then(|t| t.can_move(t.at(&carried.location)?, hub.folder).err()) {
            Some(MoveError::Here) => Some(tr!("hub.move_elsewhere")),
            Some(MoveError::Taken) => Some(tr!("hub.name_taken")),
            None => None,
        }
    } else {
        None
    };
    let (icon, action) = if carried.moving { ("move", tr!("hub.move_here")) } else { ("copy", tr!("hub.paste_here")) };
    let from = hub.projects.get(carried.project).map(|p| p.config.name.clone()).filter(|_| !here);
    let label = from.map_or_else(|| carried.name.clone(), |project| tr!("hub.carried_from", name = &carried.name, project = &project));
    match ui_kit::carry_band(ui, "hub", icon, &label, action, why, tr!("hub.carry_cancel")) {
        Some(Carry::Cancel) => hub.carried = None,
        Some(Carry::Put) => hub.put_down(),
        None => {}
    }
}

/// Ask before deleting: the files are deleted for good.
fn confirm_delete(hub: &mut HubState, ctx: &egui::Context) {
    let Some(id) = hub.deleting else { return };
    let Some((tree, node)) = hub.tree().and_then(|t| Some((t, t.node(id)?))) else {
        hub.deleting = None;
        return;
    };
    let held = if node.is_folder() { tree.files_in(id) } else { 0 };
    let project = hub.name();
    let question = match held {
        0 => tr!("hub.delete_one", name = &node.name, hub = project),
        1 => tr!("hub.delete_folder_one", name = &node.name, hub = project),
        n => tr!("hub.delete_folder", name = &node.name, n = &n.to_string(), hub = project),
    };
    let location = node.location.clone();
    let (closed, action) = ui_kit::Confirm::new(Id::unique("sc_hub_delete"), "delete", tr!("hub.delete"))
        .tone(ui_kit::Tone::Danger)
        .actions(tr!("hub.delete"), tr!("hub.carry_cancel"), None)
        .show(ctx, true, |ui| {
            ui_kit::text(ui, &question, ui_kit::Text::Report("hub:delete", false));
            ui_kit::text(ui, tr!("hub.delete_for_good"), ui_kit::Text::Report("hub:delete_warning", false));
        });
    if matches!(action, ui_kit::Action::Ok) {
        hub.selected = None;
        hub.change(move |source| source.delete(&location).map(|()| None));
    }
    if closed || matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel) {
        hub.deleting = None;
    }
}

#[cfg(test)]
mod tests;
