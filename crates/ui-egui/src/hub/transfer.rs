//! Copying a design from one project to another with what it depends on: the designs it places,
//! all the way down, and the STEP, mesh and other files it links to.
//!
//! The copy keeps the relative layout. The anchor is the folder that holds the item (for a folder,
//! the folder's parent, so the folder is recreated). A file inside the anchor goes to the same
//! relative path under the destination folder, so its relative links stay valid. A file outside the
//! anchor goes to `_dependencies/` there, and each copied design that links to it is rewritten.
//!
//! The steps, each on a worker thread (never the window's):
//! 1. [`plan`] reads the origin and the destination and lists the files, marking the ones already
//!    at the destination (conflicts). Nothing is written.
//! 2. The summary window shows the list; each conflict is renamed, replaced or reused.
//! 3. [`run`] stages the files in a temporary folder, rewrites the changed links of the staged
//!    designs, and writes each one to the destination. It stops at the first failure.
//!
//! The panel owns a `Option<Transfer>`: it makes one with [`start`], calls [`show`] every frame,
//! and, when [`Transfer::finished`] gives a report, reads the destination project again and drops
//! the transfer.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use egui::Id;
use solidcraft_engine::io::dependencies::{self as deps, Dependency};

use super::source::{Conflict, Fetched, Source, SourceError};
use crate::SolveApp;
use crate::ui_kit;

/// Most files one copy takes, with what they depend on.
const MAX_FILES: usize = 5000;
/// Deepest folder a folder copy follows.
const MAX_DEPTH: usize = 24;
/// Where files from outside the anchor go.
const OUTSIDE: &str = "_dependencies";

/// What to do with a file that is at the destination already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Copy it under a free name; the copied designs' links follow.
    #[default]
    Rename,
    /// Overwrite the one there.
    Replace,
    /// Do not copy it: the one there is used, and links stay.
    Reuse,
}

/// One file to copy.
#[derive(Clone, Debug)]
pub(crate) struct PlannedFile {
    /// Where it is read from.
    pub from: PathBuf,
    /// Where it goes, relative to the destination folder (`/`-separated).
    pub to: String,
    /// Where it goes when its conflict is renamed.
    pub renamed: String,
    pub design: bool,
    pub size: u64,
    /// Something is at `to` already.
    pub conflict: bool,
    pub choice: Choice,
}

impl PlannedFile {
    /// Where the file ends up, or the file it is replaced by: the target of links to it.
    pub fn final_to(&self) -> &str {
        match (self.conflict, self.choice) {
            (true, Choice::Rename) => &self.renamed,
            _ => &self.to,
        }
    }

    /// Whether the copy writes it.
    pub fn written(&self) -> bool {
        !(self.conflict && self.choice == Choice::Reuse)
    }
}

/// What a copy will do, as data: nothing is written until [`run`].
#[derive(Clone, Debug, Default)]
pub(crate) struct Plan {
    pub files: Vec<PlannedFile>,
    /// The item's name, for the window.
    pub item: String,
    /// Linked files that were not found: their links stay as they are.
    pub missing: Vec<String>,
    /// For each file (by index), the links of a design: the link as stored, and the file it names.
    links: Vec<Vec<(String, usize)>>,
    /// The copied folder's own folders, parents first (relative to the destination folder): made
    /// even when empty, so the copy keeps the folder's shape.
    pub folders: Vec<String>,
}

impl Plan {
    /// How many files the copy writes.
    pub fn count(&self) -> usize {
        self.files.iter().filter(|f| f.written()).count()
    }

    /// For file `index`, the new text of each link that has to change.
    fn rewrites(&self, index: usize) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        let (Some(me), Some(links)) = (self.files.get(index), self.links.get(index)) else { return map };
        for (link, target) in links {
            let Some(target) = self.files.get(*target) else { continue };
            let new = relative_link(me.final_to(), target.final_to());
            if &new != link {
                map.insert(link.clone(), new);
            }
        }
        map
    }
}

/// What a finished copy did.
#[derive(Clone, Debug, Default)]
pub(crate) struct Report {
    /// The locations written, in the destination's own terms.
    pub written: Vec<String>,
    /// Folders made (empty ones included).
    pub folders: usize,
    /// The file that stopped the copy (its destination path) and why.
    pub failure: Option<(String, SourceError)>,
}

impl Report {
    /// Whether the destination changed: the panel reads it again.
    pub fn changed(&self) -> bool {
        !self.written.is_empty() || self.folders > 0
    }
}

// ------------------------------------------------------------------------------------------ plan

/// The link text from the folder of `from` (a destination path) to `to`.
fn relative_link(from: &str, to: &str) -> String {
    let dir: Vec<&str> = from.split('/').collect();
    let dir = dir.split_last().map_or(&[][..], |(_, d)| d);
    let target: Vec<&str> = to.split('/').collect();
    let same = dir.iter().zip(&target).take_while(|(a, b)| a == b).count().min(target.len().saturating_sub(1));
    let mut out: Vec<&str> = std::iter::repeat_n("..", dir.len() - same).collect();
    out.extend(target.iter().skip(same));
    out.join("/")
}

/// Whether a destination path can be written safely: relative, no `..`, no separators of the
/// other kind, no drive.
fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path.split('/').all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains(['\\', ':', '\0']) && !c.ends_with([' ', '.']))
}

/// A name that is safe as one path component.
fn clean(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let cleaned = cleaned.trim_end_matches([' ', '.']).to_string();
    if cleaned.is_empty() || cleaned == ".." { "_".into() } else { cleaned }
}

/// The normal components of `path` as a `/`-separated relative path.
fn joined(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(clean(&n.to_string_lossy())),
            _ => None,
        })
        .collect();
    parts.join("/")
}

/// The deepest folder that holds every path.
fn common_ancestor(paths: &[&Path]) -> Option<PathBuf> {
    let mut iter = paths.iter();
    let mut common: PathBuf = iter.next()?.parent()?.to_path_buf();
    for path in iter {
        while !path.starts_with(&common) {
            if !common.pop() {
                return None;
            }
        }
    }
    (common.components().count() > 1).then_some(common)
}

/// A name based on `wanted` that nothing is at yet, under `taken` and the destination; refused
/// when every numbered name is taken.
fn free_name(wanted: &str, taken: &HashSet<String>, exists: impl Fn(&str) -> bool) -> Result<String, SourceError> {
    let (dir, file) = wanted.rsplit_once('/').map_or(("", wanted), |(d, f)| (d, f));
    let (stem, ext) = match file.rfind('.') {
        Some(i) if i > 0 => (&file[..i], &file[i..]),
        _ => (file, ""),
    };
    (2..10_000u32)
        .map(|n| if dir.is_empty() { format!("{stem} {n}{ext}") } else { format!("{dir}/{stem} {n}{ext}") })
        .find(|name| !taken.contains(&name.to_lowercase()) && !exists(name))
        .ok_or_else(|| SourceError::Exists(wanted.to_string()))
}

fn is_design(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sc"))
}

/// Every regular file in `dir`, below it, without following links, and every folder below it
/// (`dirs`, parents first). An entry that can't be read, or folders deeper than [`MAX_DEPTH`],
/// refuse the copy rather than leave files out of it.
fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) -> Result<(), SourceError> {
    if depth > MAX_DEPTH {
        return Err(SourceError::Refused(tr!("hub.transfer_too_deep", n = &MAX_DEPTH.to_string())));
    }
    let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            dirs.push(entry.path());
            walk(&entry.path(), depth + 1, out, dirs)?;
        } else if kind.is_file() {
            if out.len() >= MAX_FILES {
                return Err(SourceError::Refused(tr!("hub.transfer_too_many", n = &MAX_FILES.to_string())));
            }
            out.push(entry.path());
        }
    }
    Ok(())
}

/// The first folder on the way to `to` (under `folder` of `destination`) that is a file there: the
/// copy could not make the folder. `None` for a source with no folder on this computer.
fn blocked_by_a_file(destination: &dyn Source, folder: Option<&str>, to: &str) -> Option<String> {
    let root = destination.local_root()?;
    let mut at = folder.map_or_else(|| root.to_path_buf(), |f| root.join(f));
    let parents: Vec<&str> = to.split('/').collect();
    for (i, part) in parents.iter().enumerate().take(parents.len().saturating_sub(1)) {
        at.push(part);
        if at.exists() && !at.is_dir() {
            return Some(parents[..=i].join("/"));
        }
    }
    None
}

/// Plan the copy of the item at `location` of `origin` into `dest_folder` of `destination`.
/// Reads both; writes nothing. Runs on a worker thread.
pub(crate) fn plan(
    origin: &dyn Source,
    location: &str,
    is_folder: bool,
    destination: &dyn Source,
    dest_folder: Option<&str>,
) -> Result<Plan, SourceError> {
    let item_path = origin_path(origin, location, is_folder)?;
    let item_path = std::fs::canonicalize(&item_path).map_err(|_| SourceError::NotFound(location.to_string()))?;
    let anchor = item_path.parent().unwrap_or(&item_path).to_path_buf();
    let item = item_path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();

    let mut roots = Vec::new();
    let mut dirs = Vec::new();
    if is_folder {
        dirs.push(item_path.clone());
        walk(&item_path, 0, &mut roots, &mut dirs)?;
    } else {
        roots.push(item_path.clone());
    }

    // Every file with where it goes, the roots first; the ones outside the anchor wait for their
    // common ancestor.
    let mut files: Vec<PlannedFile> = Vec::new();
    let mut index: HashMap<PathBuf, usize> = HashMap::new();
    let mut outside: Vec<(usize, PathBuf)> = Vec::new();
    let mut missing = Vec::new();
    let mut links: Vec<Vec<(String, usize)>> = Vec::new();
    let mut direct: Vec<Vec<Dependency>> = Vec::new();

    let mut add = |path: PathBuf, design: bool, files: &mut Vec<PlannedFile>, outside: &mut Vec<(usize, PathBuf)>| -> Result<usize, SourceError> {
        if let Some(i) = index.get(&path) {
            return Ok(*i);
        }
        if files.len() >= MAX_FILES {
            return Err(SourceError::Refused(tr!("hub.transfer_too_many", n = &MAX_FILES.to_string())));
        }
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let to = match path.strip_prefix(&anchor) {
            Ok(rel) => joined(rel),
            Err(_) => String::new(),
        };
        files.push(PlannedFile { from: path.clone(), to, renamed: String::new(), design, size, conflict: false, choice: Choice::Rename });
        let i = files.len() - 1;
        if files[i].to.is_empty() {
            outside.push((i, path.clone()));
        }
        index.insert(path, i);
        Ok(i)
    };

    for root in &roots {
        add(root.clone(), is_design(root), &mut files, &mut outside)?;
    }
    // The dependencies of each design among the roots, then of each design found: the API gives the
    // whole closure of one design, so a design found later is already covered; its own direct links
    // are still read to know which file each link names.
    let mut seen_deps: Vec<Dependency> = Vec::new();
    for root in roots.iter().filter(|r| is_design(r)) {
        match deps::design_dependencies(root, MAX_FILES) {
            Ok(found) => seen_deps.extend(found),
            Err(error) => return Err(SourceError::Io(error.to_string())),
        }
    }
    for dep in seen_deps {
        match std::fs::canonicalize(&dep.path) {
            Ok(path) => {
                add(path, dep.design, &mut files, &mut outside)?;
            }
            Err(_) => missing.push(dep.link.clone()),
        }
    }
    missing.sort();
    missing.dedup();

    // The outside files: under `_dependencies/`, below the folders they share.
    let paths: Vec<&Path> = outside.iter().map(|(_, p)| p.as_path()).collect();
    let base = common_ancestor(&paths);
    let mut taken: HashSet<String> = files.iter().filter(|f| !f.to.is_empty()).map(|f| f.to.to_lowercase()).collect();
    for (i, path) in &outside {
        let rel = match base.as_ref().and_then(|b| path.strip_prefix(b).ok()) {
            Some(rel) => joined(rel),
            None => path.file_name().map(|n| clean(&n.to_string_lossy())).unwrap_or_default(),
        };
        let wanted = format!("{OUTSIDE}/{rel}");
        let to = if taken.contains(&wanted.to_lowercase()) { free_name(&wanted, &taken, |_| false)? } else { wanted };
        taken.insert(to.to_lowercase());
        if let Some(file) = files.get_mut(*i) {
            file.to = to;
        }
    }

    // What each design links to, now that every file has its place.
    for file in &files {
        let found = if file.design { deps::design_links(&file.from).unwrap_or_default() } else { Vec::new() };
        direct.push(found);
    }
    for found in &direct {
        let mut list = Vec::new();
        for dep in found {
            if let Some(target) = std::fs::canonicalize(&dep.path).ok().and_then(|p| index.get(&p).copied()) {
                list.push((dep.link.clone(), target));
            }
        }
        links.push(list);
    }

    // Conflicts, and a free name for each.
    let mut taken: HashSet<String> = files.iter().map(|f| f.to.to_lowercase()).collect();
    for file in &mut files {
        if !safe_relative(&file.to) {
            return Err(SourceError::Refused(tr!("hub.transfer_unsafe", name = &file.to)));
        }
        if let Some(blocked) = blocked_by_a_file(destination, dest_folder, &file.to) {
            return Err(SourceError::Refused(tr!("hub.transfer_blocked", name = &blocked)));
        }
        file.conflict = destination.exists(dest_folder, &file.to);
        if file.conflict {
            file.renamed = free_name(&file.to, &taken, |name| destination.exists(dest_folder, name))?;
            taken.insert(file.renamed.to_lowercase());
        }
    }
    let folders: Vec<String> = dirs.iter().filter_map(|d| d.strip_prefix(&anchor).ok()).map(joined).filter(|f| !f.is_empty()).collect();
    if files.is_empty() && folders.is_empty() {
        return Err(SourceError::NotFound(tr!("hub.transfer_nothing").to_string()));
    }
    Ok(Plan { files, item, missing, links, folders })
}

/// The item on this computer.
fn origin_path(origin: &dyn Source, location: &str, is_folder: bool) -> Result<PathBuf, SourceError> {
    if is_folder {
        let root = origin.local_root().ok_or_else(|| SourceError::Refused(tr!("hub.transfer_not_local").to_string()))?;
        if !safe_relative(location) {
            return Err(SourceError::Refused(tr!("hub.transfer_unsafe", name = location)));
        }
        return Ok(root.join(location));
    }
    let Fetched::Local(path) = origin.fetch(location)?;
    Ok(path)
}

// ------------------------------------------------------------------------------------------- run

static STAGES: AtomicU64 = AtomicU64::new(0);

/// A temporary folder removed when dropped.
struct Staging(PathBuf);

impl Staging {
    fn new() -> Result<Self, SourceError> {
        let n = STAGES.fetch_add(1, Ordering::Relaxed);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("solidcraft-transfer-{}-{stamp}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Copy what `plan` lists into `dest_folder` of `destination`: stage each file, rewrite the links
/// of the designs, write it. `progress(done, total)` is called before each file. It stops at the
/// first failure; the report lists what was written until then. Runs on a worker thread.
pub(crate) fn run(plan: &Plan, destination: &dyn Source, dest_folder: Option<&str>, progress: impl Fn(usize, usize)) -> Result<Report, SourceError> {
    let total = plan.count();
    let mut report = Report::default();
    if let Some(bad) = plan.files.iter().find(|f| f.written() && !safe_relative(f.final_to())) {
        return Err(SourceError::Refused(tr!("hub.transfer_unsafe", name = bad.final_to())));
    }
    for folder in &plan.folders {
        if !safe_relative(folder) {
            return Err(SourceError::Refused(tr!("hub.transfer_unsafe", name = folder)));
        }
        let (parent, name) = folder.rsplit_once('/').map_or((None, folder.as_str()), |(p, n)| (Some(p), n));
        let parent = match (dest_folder, parent) {
            (Some(d), Some(p)) => Some(format!("{d}/{p}")),
            (Some(d), None) => Some(d.to_string()),
            (None, p) => p.map(str::to_string),
        };
        match destination.create_folder(parent.as_deref(), name) {
            Ok(_) => report.folders += 1,
            Err(SourceError::Exists(_)) => {}
            Err(error) => {
                report.failure = Some((folder.clone(), error));
                return Ok(report);
            }
        }
    }
    let staging = Staging::new()?;
    let mut done = 0;
    for (i, file) in plan.files.iter().enumerate() {
        if !file.written() {
            continue;
        }
        progress(done, total);
        let to = file.final_to();
        match write_one(plan, i, file, destination, dest_folder, &staging.0) {
            Ok(location) => report.written.push(location),
            Err(error) => {
                report.failure = Some((to.to_string(), error));
                return Ok(report);
            }
        }
        done += 1;
    }
    progress(done, total);
    Ok(report)
}

fn write_one(
    plan: &Plan,
    i: usize,
    file: &PlannedFile,
    destination: &dyn Source,
    folder: Option<&str>,
    staging: &Path,
) -> Result<String, SourceError> {
    let name = file.from.file_name().ok_or_else(|| SourceError::NotFound(file.to.clone()))?;
    let dir = staging.join(i.to_string());
    std::fs::create_dir_all(&dir)?;
    let staged = dir.join(name);
    std::fs::copy(&file.from, &staged)?;
    if file.design {
        let map = plan.rewrites(i);
        if !map.is_empty() {
            deps::rewrite_design_links(&staged, &map).map_err(|e| SourceError::Io(e.to_string()))?;
        }
    }
    let conflict = if file.conflict && file.choice == Choice::Replace { Conflict::Replace } else { Conflict::Refuse };
    let result = destination.write_file(folder, file.final_to(), &staged, conflict);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

// -------------------------------------------------------------------------------------------- UI

enum Event {
    Progress(usize, usize),
    Finished(Result<Report, SourceError>),
}

enum Stage {
    Planning(Receiver<Result<Plan, SourceError>>),
    Choosing(Plan),
    Running {
        events: Receiver<Event>,
        done: usize,
        total: usize,
    },
    Done(Report),
    /// Nothing was written and the window is gone.
    Closed,
}

/// A copy under way, from the question to the report.
pub(crate) struct Transfer {
    to: Arc<dyn Source>,
    to_folder: Option<String>,
    /// The destination project: its id (names may repeat) and the name the window shows.
    to_id: String,
    to_name: String,
    item: String,
    stage: Stage,
    /// The final status was shown.
    announced: bool,
    /// [`Transfer::take_written`] gave its answer.
    taken: bool,
}

/// Start a copy of `item_location` of `from` into `to_folder` of `to` (project `to_id`, named
/// `to_name` in the window). Planning runs on a worker thread; the window shows the summary when it is done.
pub(crate) fn start(
    from: Arc<dyn Source>,
    item_location: String,
    item_is_folder: bool,
    to: Arc<dyn Source>,
    to_folder: Option<String>,
    (to_id, to_name): (String, String),
) -> Transfer {
    let item = item_location.rsplit('/').next().unwrap_or_default().to_string();
    let (sender, receiver) = channel();
    let (dest, folder) = (to.clone(), to_folder.clone());
    let spawned = if cfg!(target_arch = "wasm32") {
        Err(std::io::Error::other("no threads"))
    } else {
        std::thread::Builder::new().name("hub-transfer-plan".into()).spawn(move || {
            let _ = sender.send(plan(from.as_ref(), &item_location, item_is_folder, dest.as_ref(), folder.as_deref()));
        })
    };
    let stage = match spawned {
        Ok(_) => Stage::Planning(receiver),
        Err(_) => {
            let (failed, rx) = channel();
            let _ = failed.send(Err(SourceError::Refused(tr!("hub.transfer_unavailable").to_string())));
            Stage::Planning(rx)
        }
    };
    Transfer { to, to_folder, to_id, to_name, item, stage, announced: false, taken: false }
}

impl Transfer {
    /// Once, right after the copy wrote files (all of them or the ones before a failure): the
    /// project's id and the location of the first file written (the copied item), so the panel
    /// reads that project again and points the item out. Then `None`; also `None` when nothing was
    /// written. Call it every frame after [`show`], which drops the transfer afterwards.
    pub(crate) fn take_written(&mut self) -> Option<(String, Option<String>)> {
        if self.taken {
            return None;
        }
        let Stage::Done(report) = &self.stage else { return None };
        self.taken = true;
        report.changed().then(|| (self.to_id.clone(), report.written.first().cloned()))
    }

    fn start_run(&mut self, plan: Plan) {
        let total = plan.count();
        let (sender, events) = channel();
        let (to, folder) = (self.to.clone(), self.to_folder.clone());
        let ahead = sender.clone();
        let spawned = std::thread::Builder::new().name("hub-transfer-run".into()).spawn(move || {
            let result = run(&plan, to.as_ref(), folder.as_deref(), |done, total| {
                let _ = ahead.send(Event::Progress(done, total));
            });
            let _ = sender.send(Event::Finished(result));
        });
        self.stage = match spawned {
            Ok(_) => Stage::Running { events, done: 0, total },
            Err(error) => Stage::Done(Report { failure: Some((String::new(), SourceError::Io(error.to_string()))), ..Report::default() }),
        };
    }
}

fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {}", UNITS[unit]) }
}

/// Draw the copy window and move the transfer along. Call every frame while `transfer` is `Some`.
pub(super) fn show(app: &mut SolveApp, transfer: &mut Option<Transfer>, ctx: &egui::Context) {
    let Some(t) = transfer.as_mut() else { return };
    // Move the worker's results into the stage.
    let mut failure: Option<SourceError> = None;
    match &mut t.stage {
        Stage::Planning(receiver) => match receiver.try_recv() {
            Ok(Ok(plan)) => t.stage = Stage::Choosing(plan),
            Ok(Err(error)) => failure = Some(error),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => failure = Some(SourceError::Io(tr!("hub.transfer_unavailable").to_string())),
        },
        Stage::Running { events, done, total } => loop {
            match events.try_recv() {
                Ok(Event::Progress(d, n)) => (*done, *total) = (d, n),
                Ok(Event::Finished(Ok(report))) => {
                    t.stage = Stage::Done(report);
                    break;
                }
                Ok(Event::Finished(Err(error))) => {
                    t.stage = Stage::Done(Report { failure: Some((String::new(), error)), ..Report::default() });
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    t.stage = Stage::Done(Report {
                        failure: Some((String::new(), SourceError::Io(tr!("hub.transfer_unavailable").to_string()))),
                        ..Report::default()
                    });
                    break;
                }
            }
        },
        _ => {}
    }
    if let Some(error) = failure {
        app.set_status(error.to_string(), true);
        *transfer = None;
        return;
    }
    if let Stage::Done(report) = &t.stage {
        if !t.announced {
            t.announced = true;
            let text = match &report.failure {
                None if report.written.len() == 1 => (tr!("hub.transfer_done_one", to = &t.to_name), false),
                None => (tr!("hub.transfer_done", n = &report.written.len().to_string(), to = &t.to_name), false),
                Some((file, why)) => (tr!("hub.transfer_failed", file = file, why = &why.to_string(), n = &report.written.len().to_string()), true),
            };
            app.set_localized_status(text.0, text.1);
            return;
        }
        // The panel asks `take_written` after this call: drop the transfer on the next frame.
        if t.taken || !report.changed() {
            *transfer = None;
        }
        return;
    }
    if matches!(t.stage, Stage::Closed) {
        *transfer = None;
        return;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(100));

    let title = tr!("hub.transfer_title", to = &t.to_name);
    let id = Id::unique("sc_hub_transfer");
    let mut ok = false;
    let mut cancel = false;
    match &mut t.stage {
        Stage::Planning(_) => {
            let item = t.item.clone();
            let (closed, action) = confirm(id, &title, "", false).show(ctx, false, |ui| {
                ui_kit::text(ui, &tr!("hub.transfer_planning", name = &item), ui_kit::Text::Report("hub:transfer:planning", false));
            });
            cancel = closed || matches!(action, ui_kit::Action::Cancel);
        }
        Stage::Running { done, total, .. } => {
            let (done, total) = (*done, *total);
            // The copy can't be stopped half way: no Cancel, no close button, while it runs.
            let mut running = confirm(id, &title, "", false).actions("", "", None);
            running.window = running.window.required();
            let _ = running.show(ctx, false, |ui| {
                ui_kit::text(
                    ui,
                    &tr!("hub.transfer_copying", done = &done.to_string(), total = &total.to_string()),
                    ui_kit::Text::Report("hub:transfer:copying", false),
                );
                ui_kit::progress(ui, "hub_transfer", if total == 0 { 0.0 } else { done as f32 / total as f32 });
            });
        }
        Stage::Choosing(plan) => {
            let n = plan.count();
            let label = if n == 1 { tr!("hub.transfer_copy_one").to_string() } else { tr!("hub.transfer_copy", n = &n.to_string()).to_string() };
            let valid = n > 0 || !plan.folders.is_empty();
            let (closed, action) = confirm(id, &title, &label, true).show(ctx, valid, |ui| summary(ui, plan, &t.to_name));
            ok = matches!(action, ui_kit::Action::Ok);
            cancel = closed || matches!(action, ui_kit::Action::Cancel);
        }
        _ => {}
    }
    publish_buttons();
    if cancel {
        *transfer = None;
    } else if ok && let Stage::Choosing(plan) = std::mem::replace(&mut t.stage, Stage::Closed) {
        t.start_run(plan);
    }
}

/// The scenario targets of the footer, once the window drew.
fn publish_buttons() {
    for (label, target) in [("OK", "hub:transfer:ok"), ("Cancel", "hub:transfer:cancel")] {
        if let Some(at) = solidcraft_ui_registry::handle_at(&format!("dialog:{label}")) {
            solidcraft_ui_registry::publish_handle(target, at);
        }
    }
}

fn confirm<'a>(id: Id, title: &'a str, ok: &'a str, wide: bool) -> ui_kit::Confirm<'a> {
    let mut confirm = ui_kit::Confirm::new(id, "folder", title).actions(if ok.is_empty() { "" } else { ok }, "Cancel", None);
    if wide {
        confirm.window = confirm.window.cards(2.0);
    }
    confirm
}

/// The list of files with the choice for each conflict.
fn summary(ui: &mut egui::Ui, plan: &mut Plan, to_name: &str) {
    let n = plan.count();
    let line = if n == 1 {
        tr!("hub.transfer_summary_one", name = &plan.item, to = to_name)
    } else {
        tr!("hub.transfer_summary", name = &plan.item, n = &n.to_string(), to = to_name)
    };
    ui_kit::text(ui, &line, ui_kit::Text::Report("hub:transfer:summary", false));
    if plan.files.iter().any(|f| f.to.starts_with(OUTSIDE)) {
        ui_kit::text(ui, tr!("hub.transfer_outside"), ui_kit::Text::Hint("hub:transfer:note"));
    }
    if !plan.missing.is_empty() {
        ui_kit::text(ui, &tr!("hub.transfer_missing", files = &plan.missing.join(", ")), ui_kit::Text::Error("hub:transfer:missing"));
    }
    let labels = [tr!("hub.transfer_rename"), tr!("hub.transfer_replace"), tr!("hub.transfer_reuse")];
    let choices = [Choice::Rename, Choice::Replace, Choice::Reuse];
    for (i, file) in plan.files.iter_mut().enumerate() {
        let shown = if file.conflict && file.choice == Choice::Rename { &file.renamed } else { &file.to };
        let line = if file.written() { format!("{shown}   {}", size_text(file.size)) } else { format!("{}   {}", file.to, tr!("hub.transfer_kept")) };
        let top = ui.cursor().top();
        ui_kit::text(ui, &line, ui_kit::Text::Inline);
        if file.conflict {
            ui_kit::text(ui, tr!("hub.transfer_conflict"), ui_kit::Text::Hint("hub:transfer:conflict"));
            let names: Vec<String> = ["rename", "replace", "reuse"].iter().map(|c| format!("hub:transfer:choice:{i}:{c}")).collect();
            let targets: Vec<&str> = names.iter().map(String::as_str).collect();
            let mut selected = choices.iter().position(|c| *c == file.choice).unwrap_or(0);
            if ui_kit::segmented(ui, &mut selected, &labels, ui_kit::Segments { compact: true, targets: &targets, ..Default::default() })
                && let Some(choice) = choices.get(selected)
            {
                file.choice = *choice;
            }
        }
        let rect = egui::Rect::from_x_y_ranges(ui.min_rect().x_range(), top..=ui.cursor().top());
        solidcraft_ui_registry::publish_target(&format!("hub:transfer:file:{i}"), rect);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use solidcraft_engine::doc::{DesignLink, Document};

    use super::super::tree::Tree;
    use super::*;

    /// A project in a plain folder: just enough of a source to copy into and out of.
    struct Dir(PathBuf);

    impl Dir {
        fn at(&self, folder: Option<&str>, relative: &str) -> PathBuf {
            match folder {
                Some(f) => self.0.join(f).join(relative),
                None => self.0.join(relative),
            }
        }
    }

    impl Source for Dir {
        fn caps(&self) -> super::super::source::Caps {
            super::super::source::Caps { write: true, ..Default::default() }
        }

        fn scan(&self) -> Result<Tree, SourceError> {
            Err(SourceError::ReadOnly)
        }

        fn fetch(&self, location: &str) -> Result<Fetched, SourceError> {
            Ok(Fetched::Local(self.0.join(location)))
        }

        fn local_root(&self) -> Option<PathBuf> {
            Some(self.0.clone())
        }

        fn write_file(&self, folder: Option<&str>, relative: &str, from: &Path, conflict: Conflict) -> Result<String, SourceError> {
            let to = self.at(folder, relative);
            if to.exists() && conflict == Conflict::Refuse {
                return Err(SourceError::Exists(relative.to_string()));
            }
            std::fs::create_dir_all(to.parent().unwrap())?;
            std::fs::copy(from, &to)?;
            Ok(relative.to_string())
        }

        fn exists(&self, folder: Option<&str>, relative: &str) -> bool {
            self.at(folder, relative).exists()
        }

        fn create_folder(&self, parent: Option<&str>, name: &str) -> Result<String, SourceError> {
            let to = self.at(parent, name);
            if to.exists() {
                return Err(SourceError::Exists(name.to_string()));
            }
            std::fs::create_dir_all(&to)?;
            Ok(name.to_string())
        }
    }

    fn case(name: &str) -> (Dir, Dir) {
        let base = std::env::temp_dir().join(format!("solidcraft-transfer-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("origin")).unwrap();
        std::fs::create_dir_all(base.join("dest")).unwrap();
        (Dir(base.join("origin")), Dir(base.join("dest")))
    }

    /// A design at `path` (below the origin) linking to `links`.
    fn design(root: &Dir, path: &str, links: &[&str]) {
        let mut doc = Document::default();
        for (i, link) in links.iter().enumerate() {
            doc.links.insert(i as u64 + 1, DesignLink { path: (*link).into(), feature: 1, ..Default::default() });
        }
        let file = root.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, solidcraft_engine::io::write_design_container(&doc).unwrap()).unwrap();
    }

    fn step(root: &Dir, path: &str) {
        let file = root.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"ISO-10303-21;\nEND-ISO-10303-21;\n").unwrap();
    }

    fn plan_of(origin: &Dir, item: &str, folder: bool, dest: &Dir, into: Option<&str>) -> Plan {
        plan(origin, item, folder, dest, into).unwrap()
    }

    fn copy(plan: &Plan, dest: &Dir, into: Option<&str>) -> Report {
        run(plan, dest, into, |_, _| {}).unwrap()
    }

    #[test]
    fn empty_folders_come_along_and_a_file_in_the_way_or_a_deep_folder_refuse_the_copy() {
        let (origin, dest) = case("shape");
        std::fs::create_dir_all(origin.0.join("Box/Sub/Empty")).unwrap();
        let only_folders = plan_of(&origin, "Box", true, &dest, Some("In"));
        assert_eq!(only_folders.folders, ["Box", "Box/Sub", "Box/Sub/Empty"]);
        std::fs::create_dir_all(dest.0.join("In")).unwrap();
        let report = copy(&only_folders, &dest, Some("In"));
        assert!(report.failure.is_none() && report.changed(), "{:?}", report.failure);
        assert!(dest.0.join("In/Box/Sub/Empty").is_dir());

        std::fs::write(origin.0.join("Box/Sub/part.step"), b"step").unwrap();
        std::fs::write(dest.0.join("Blocked"), b"a file").unwrap();
        std::fs::create_dir_all(origin.0.join("Blocked")).unwrap();
        std::fs::write(origin.0.join("Blocked/part.step"), b"step").unwrap();
        assert!(matches!(plan(&origin, "Blocked", true, &dest, None), Err(SourceError::Refused(_))));

        let mut deep = origin.0.join("Deep");
        for i in 0..=MAX_DEPTH + 1 {
            deep.push(format!("d{i}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("far.step"), b"step").unwrap();
        assert!(matches!(plan(&origin, "Deep", true, &dest, None), Err(SourceError::Refused(_))));
    }

    #[test]
    fn a_rename_with_no_free_name_left_is_refused() {
        assert!(free_name("pin.step", &HashSet::new(), |_| true).is_err());
        assert_eq!(free_name("a/pin.step", &HashSet::new(), |n| n != "a/pin 3.step").unwrap(), "a/pin 3.step");
    }

    fn tos(plan: &Plan) -> Vec<String> {
        let mut v: Vec<String> = plan.files.iter().map(|f| f.to.clone()).collect();
        v.sort();
        v
    }

    fn links_of(path: &Path) -> Vec<String> {
        solidcraft_engine::io::dependencies::design_links(path).unwrap().into_iter().map(|d| d.link).collect()
    }

    /// Every link of every design under `root` names a file that is there.
    fn assert_links_resolve(root: &Path) {
        let mut files = Vec::new();
        walk(root, 0, &mut files, &mut Vec::new()).unwrap();
        // A conflict fixture's own file ("theirs") is not a design.
        for file in files.iter().filter(|f| is_design(f) && std::fs::read(f).is_ok_and(|b| b != b"theirs")) {
            for dep in solidcraft_engine::io::dependencies::design_links(file).unwrap() {
                assert!(dep.path.exists(), "{} links to {} which is not there", file.display(), dep.link);
            }
        }
    }

    #[test]
    fn what_is_inside_the_anchor_keeps_its_layout_and_its_links() {
        let (origin, dest) = case("inside");
        design(&origin, "p/asm/top.sc", &["sub/inner.sc", "model.step"]);
        design(&origin, "p/asm/sub/inner.sc", &["../model.step", "deep/more.sc"]);
        design(&origin, "p/asm/sub/deep/more.sc", &[]);
        step(&origin, "p/asm/model.step");
        let plan = plan_of(&origin, "p/asm/top.sc", false, &dest, Some("Copy"));
        assert_eq!(tos(&plan), ["model.step", "sub/deep/more.sc", "sub/inner.sc", "top.sc"]);
        assert!(plan.files.iter().all(|f| !f.conflict));
        assert!(plan.rewrites(0).is_empty() && (0..plan.files.len()).all(|i| plan.rewrites(i).is_empty()));
        let report = copy(&plan, &dest, Some("Copy"));
        assert_eq!((report.written.len(), report.failure.is_none()), (4, true));
        assert_eq!(links_of(&dest.0.join("Copy/top.sc")), ["sub/inner.sc", "model.step"]);
        assert_eq!(std::fs::read(dest.0.join("Copy/top.sc")).unwrap(), std::fs::read(origin.0.join("p/asm/top.sc")).unwrap());
        assert_links_resolve(&dest.0);
    }

    #[test]
    fn what_is_outside_the_anchor_goes_to_dependencies_and_the_links_follow() {
        let (origin, dest) = case("outside");
        design(&origin, "asm/top.sc", &["../parts/a.sc"]);
        design(&origin, "parts/a.sc", &["b.step", "../lib/c.sc"]);
        step(&origin, "parts/b.step");
        design(&origin, "lib/c.sc", &[]);
        let plan = plan_of(&origin, "asm/top.sc", false, &dest, None);
        assert_eq!(tos(&plan), ["_dependencies/lib/c.sc", "_dependencies/parts/a.sc", "_dependencies/parts/b.step", "top.sc"]);
        assert!(dest.0.read_dir().unwrap().next().is_none(), "planning writes nothing");
        let report = copy(&plan, &dest, None);
        assert!(report.failure.is_none() && report.changed(), "{report:?}");
        assert_eq!(links_of(&dest.0.join("top.sc")), ["_dependencies/parts/a.sc"]);
        assert_eq!(links_of(&dest.0.join("_dependencies/parts/a.sc")), ["b.step", "../lib/c.sc"]);
        assert_links_resolve(&dest.0);
        // The origin is untouched.
        assert_eq!(links_of(&origin.0.join("asm/top.sc")), ["../parts/a.sc"]);
    }

    #[test]
    fn a_folder_is_recreated_and_reaches_outside_through_its_parent() {
        let (origin, dest) = case("folder");
        design(&origin, "p/Box/a.sc", &["../shared/s.step", "sub/b.sc"]);
        design(&origin, "p/Box/sub/b.sc", &[]);
        step(&origin, "p/shared/s.step");
        let plan = plan_of(&origin, "p/Box", true, &dest, Some("In"));
        // The folder's parent is the anchor: a sibling folder it reaches keeps its place beside it.
        assert_eq!(tos(&plan), ["Box/a.sc", "Box/sub/b.sc", "shared/s.step"]);
        copy(&plan, &dest, Some("In"));
        assert_eq!(links_of(&dest.0.join("In/Box/a.sc")), ["../shared/s.step", "sub/b.sc"]);
        assert_links_resolve(&dest.0);
    }

    #[test]
    fn designs_that_link_each_other_in_a_circle_are_copied_once() {
        let (origin, dest) = case("cycle");
        design(&origin, "a.sc", &["b.sc"]);
        design(&origin, "b.sc", &["a.sc"]);
        let plan = plan_of(&origin, "a.sc", false, &dest, None);
        assert_eq!(tos(&plan), ["a.sc", "b.sc"]);
        copy(&plan, &dest, None);
        assert_links_resolve(&dest.0);
    }

    fn conflicting() -> (Dir, Dir, Plan) {
        let (origin, dest) = case(&format!("conflict-{:?}", std::thread::current().id()).replace(['(', ')'], ""));
        design(&origin, "top.sc", &["sub/inner.sc"]);
        design(&origin, "sub/inner.sc", &["../m.step"]);
        step(&origin, "m.step");
        std::fs::create_dir_all(dest.0.join("In/sub")).unwrap();
        std::fs::write(dest.0.join("In/sub/inner.sc"), b"theirs").unwrap();
        let plan = plan_of(&origin, "top.sc", false, &dest, Some("In"));
        (origin, dest, plan)
    }

    fn inner(plan: &mut Plan) -> &mut PlannedFile {
        plan.files.iter_mut().find(|f| f.to == "sub/inner.sc").unwrap()
    }

    #[test]
    fn a_conflict_is_marked_and_renamed_by_default_with_the_links_following() {
        let (_origin, dest, plan) = conflicting();
        assert_eq!(plan.files.iter().filter(|f| f.conflict).count(), 1);
        assert_eq!(plan.files.iter().find(|f| f.conflict).unwrap().renamed, "sub/inner 2.sc");
        copy(&plan, &dest, Some("In"));
        assert_eq!(std::fs::read(dest.0.join("In/sub/inner.sc")).unwrap(), b"theirs");
        assert_eq!(links_of(&dest.0.join("In/top.sc")), ["sub/inner 2.sc"]);
        assert_links_resolve(&dest.0);
    }

    #[test]
    fn replace_overwrites_and_reuse_leaves_the_existing_file_with_its_links() {
        let (origin, dest, mut plan) = conflicting();
        inner(&mut plan).choice = Choice::Replace;
        copy(&plan, &dest, Some("In"));
        assert_eq!(std::fs::read(dest.0.join("In/sub/inner.sc")).unwrap(), std::fs::read(origin.0.join("sub/inner.sc")).unwrap());
        assert_eq!(links_of(&dest.0.join("In/top.sc")), ["sub/inner.sc"]);

        let (_origin, dest, mut plan) = conflicting();
        inner(&mut plan).choice = Choice::Reuse;
        assert_eq!(plan.count(), 2);
        let report = copy(&plan, &dest, Some("In"));
        assert_eq!(report.written.len(), 2);
        assert_eq!(std::fs::read(dest.0.join("In/sub/inner.sc")).unwrap(), b"theirs");
        assert_eq!(links_of(&dest.0.join("In/top.sc")), ["sub/inner.sc"]);
    }

    #[test]
    fn nothing_is_written_before_run_and_a_failure_stops_the_copy() {
        let (_origin, dest, mut plan) = conflicting();
        assert!(!dest.0.join("In/top.sc").exists() && !dest.0.join("In/m.step").exists());
        // A file that appeared after the plan: written Refuse, so the copy stops there.
        inner(&mut plan).choice = Choice::Replace;
        inner(&mut plan).conflict = false;
        let report = copy(&plan, &dest, Some("In"));
        let (file, error) = report.failure.unwrap();
        assert_eq!((file.as_str(), matches!(error, SourceError::Exists(_))), ("sub/inner.sc", true));
        assert_eq!(report.written.len(), plan.files.iter().position(|f| f.to == "sub/inner.sc").unwrap());
    }

    #[test]
    fn a_hostile_path_cannot_leave_the_destination() {
        let (origin, dest) = case("hostile");
        design(&origin, "asm/top.sc", &["../../escape.sc", "..\\..\\win.sc"]);
        design(&origin, "../escape.sc", &[]);
        let plan = plan_of(&origin, "asm/top.sc", false, &dest, Some("In"));
        assert!(plan.files.iter().all(|f| safe_relative(&f.to)), "{:?}", tos(&plan));
        copy(&plan, &dest, Some("In"));
        // The fixture itself put `escape.sc` beside the origin; nothing may land outside `In`.
        assert!(!dest.0.join("escape.sc").exists() && !dest.0.join("win.sc").exists());
        assert!(dest.0.read_dir().unwrap().flatten().all(|e| e.file_name() == "In"));

        let mut bad = plan.clone();
        for to in ["../x.sc", "/etc/x.sc", "a/../../x.sc", "C:/x.sc", "a\\b.sc", ""] {
            bad.files[0].to = to.to_string();
            assert!(matches!(run(&bad, &dest, None, |_, _| {}), Err(SourceError::Refused(_))), "{to:?}");
        }
        assert_eq!(relative_link("a/b/c.sc", "a/d/e.step"), "../d/e.step");
        assert_eq!(relative_link("c.sc", "_dependencies/e.step"), "_dependencies/e.step");
        assert_eq!(clean("a:b*c"), "a_b_c");
    }

    #[test]
    fn a_missing_item_and_a_path_out_of_the_project_are_refused() {
        let (origin, dest) = case("refused");
        assert!(matches!(plan(&origin, "nope.sc", false, &dest, None), Err(SourceError::NotFound(_))));
        assert!(matches!(plan(&origin, "../x", true, &dest, None), Err(SourceError::Refused(_))));
    }
}
