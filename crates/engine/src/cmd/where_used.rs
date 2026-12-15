//! `inspect.where_used` and `assembly.propagate` (#24118): which designs link a design, directly
//! or through others, and bringing them up to date, children before parents.
//!
//! A design stores the file of each linked component in its `document.json`
//! (`DesignLink::path`, relative to its own folder once saved). The scan reads only that part of
//! every `.sc` design under the folder it is given (`solidcraft_io::read_design_link_paths`): no
//! geometry, cache or blob is read, and nothing is evaluated. Every folder and file goes through
//! the caller's folder scope (`solidcraft_io::vfs`), as the files a link names do; a link that
//! the scope or the network rules refuse is not followed.
//!
//! A design's `document.json` is read whole, and an assembly's can be large, so the scan reads
//! several designs at once, and keeps what it read for the next scans of this process: a design
//! whose file has the same size, times and identity is not read again.
//!
//! Propagating opens each parent in a session of its own, never the caller's: it runs
//! `component.update_links` there as the user would, saves it, and drops it, so the design open
//! in the caller's session is neither replaced nor changed.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::CommandSpec;
use super::design_link::{absolute, real_file, resolve, same_file};
use crate::params::{bad, str_};
use crate::schema::where_used::{
    DEFAULT_DEPTH, MAX_DEPTH, MAX_DESIGNS, MAX_FOLDER_DEPTH, MAX_FOLDERS, MAX_UNREADABLE, PropagateParams, PropagateResult, PropagateStep,
    UnreadableDesign, WhereUsedParams, WhereUsedParent, WhereUsedResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const WHERE_USED_CONTRACT: TypedContract<WhereUsedParams> = TypedContract::new();
const PROPAGATE_CONTRACT: TypedContract<PropagateParams> = TypedContract::new();

/// The most files one folder may hold for the scan to read it (every kind of file counts).
const FILES_PER_FOLDER: usize = 100_000;

/// The most links of one design that are followed.
const MAX_LINKS: usize = 10_000;

/// The most links followed in the whole scan, all designs together. Every link not seen before
/// costs a filesystem lookup, so this bounds that cost whatever the folder holds (10000 designs
/// of 10000 links each would be 10^8 lookups).
const MAX_TOTAL_LINKS: usize = 100_000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.where_used", "Where Used", crate::checked!("inspect.where_used", where_used_command))
        .icon("chain")
        .noundo()
        .doc_only()
        .any_part()
        .contract(&WHERE_USED_CONTRACT)
        .output(output_schema_for::<WhereUsedResult>)
        .params(
        "path: the design to look for (.sc); root: a folder scanned recursively for .sc designs; max_depth?: levels of parents to follow, 1 to 256 \
         (default 32; 1 is the designs that link `path` themselves) → parents [{path, depth, uses, cycle?}] (every design under root that links \
         `path`, directly or through other designs, each once, nearest first), order (the same designs, children before parents, designs in or above a \
         cycle last), scanned, truncated, unreadable, unreadable_count, warnings. Only the link information of each design is read (no geometry is \
         opened or evaluated), inside the folders the caller may read; links are followed only to files the caller may reach, and symbolic links \
         are not entered, nor are folders whose name starts with a dot. Only .sc (and legacy .solidcraft) designs are scanned, for their component \
         links: a drawing's sources, plain .json designs and .scdwg drawings are not. At most 10000 designs (unreadable ones count), 20000 folders, \
         32 folder levels, 10000 links a design and 100000 links in all are read (truncated says a cap was reached); a relative path is read from \
         the app's working folder",
    ),
    CommandSpec::new("assembly.propagate", "Propagate Changes", crate::checked!("assembly.propagate", propagate_command))
        .icon("update")
        .noundo()
        .doc_only()
        .any_part()
        .contract(&PROPAGATE_CONTRACT)
        .output(output_schema_for::<PropagateResult>)
        .params(
        "path: the design that changed (.sc); root: a folder scanned recursively for the designs above it (see inspect.where_used); \
         dry_run?: bool (default true: evaluate each update in memory, report what it would do and write nothing); max_depth?: levels of \
         parents, 1 to 256 (default 32) → steps [{path, depth, status, updated, unchanged, warnings, saved, error?}] in bottom-up order \
         (children before parents, each design once), direct, transitive, saved, problems, scanned, truncated, unreadable?, unreadable_count? \
         (designs under root whose links could not be read, so a parent may be missing; left out when none), warnings. Without dry_run each \
         design above `path` is opened on its own, its links \
         updated as component.update_links does (so a design is read after the designs it links were saved), and saved; the design open in this \
         session is not replaced or changed, and is skipped (status skipped) when it is one of them, as is a design another tab or app has open \
         or one a newer SolidCraft saved, or one with a link an importer plugin reads (its code runs only with the user's go: use \
         component.update_links in the app). A dry run opens each design in a session of its own and shows its steps as a real run would find them \
         (status planned, or failed or skipped with the reason; warnings carry joint conflicts and features that would fail), each design read as \
         it is on disk. A design with a link it cannot read, or whose update makes a feature fail that did not fail before, is not saved and is \
         named in steps (status failed); the designs that link a failed or skipped design are not updated either (status skipped, named in a \
         warning), the others go on. A \
         signed design loses its signature's coverage when saved (a warning says so). A cancelled run may already have saved the first designs in \
         bottom-up order: a dry run shows what is left. The folders must be allowed for writing as well as reading",
    ),
];

/// A design found under the scanned folder.
struct Design {
    /// Where it is, as listed.
    file: PathBuf,
    /// What it is, for comparing with the files links name ([`key_of`]).
    key: PathBuf,
    /// The designs and files its component links name, by [`key_of`].
    links: BTreeSet<PathBuf>,
}

/// What reading a folder of designs found.
#[derive(Default)]
struct Scan {
    designs: Vec<Design>,
    truncated: bool,
    unreadable: Vec<UnreadableDesign>,
    unreadable_count: usize,
    warnings: Vec<String>,
}

impl Scan {
    fn unreadable(&mut self, path: &Path, error: String) {
        self.unreadable_count += 1;
        if self.unreadable.len() < MAX_UNREADABLE {
            self.unreadable.push(UnreadableDesign { path: show(path), error });
        }
    }
}

fn show(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// What names `file` when links to it are compared: the place it really is when it exists
/// (links, case and `..` followed), else its path as written. `file` is absolute; the answers are
/// kept in `known`.
fn key_of(file: &Path, known: &mut HashMap<PathBuf, PathBuf>) -> PathBuf {
    known.entry(file.to_path_buf()).or_insert_with(|| real_file(file).unwrap_or_else(|| file.to_path_buf())).clone()
}

/// Designs read at once by a scan. Each reader holds one design's whole `document.json` while it
/// reads it, so they are few.
const READERS: usize = 4;

/// Designs read together ahead of the scan: a scan that is cancelled, or that reaches a cap, waits
/// for one such batch at most.
const READ_AHEAD: usize = 32;

/// The most designs whose links are kept between scans ([`MEMORY`]).
const MAX_REMEMBERED: usize = 2 * MAX_DESIGNS;

/// The most link names kept between scans, all designs together.
const MAX_REMEMBERED_LINKS: usize = 2 * MAX_TOTAL_LINKS;

/// A design's links are kept only if its file was last written at least this long before they
/// were read: a file written again within one tick of its file system's clock (two seconds on FAT)
/// could keep its time and its size.
const SETTLED: Duration = Duration::from_secs(5);

/// What the links read from a design depend on: its file's version and the design size limit
/// ([`solidcraft_io::design_link_paths_version`]).
type Version = (solidcraft_io::vfs::FileVersion, usize);

/// What reading a design's links gave: the files they name, or why it failed.
type LinkRead = std::result::Result<Vec<String>, String>;

/// The links read from one design file.
struct Remembered {
    version: Version,
    names: Vec<String>,
    /// When it was last used ([`Memory::clock`]).
    used: u64,
}

/// The links of the designs earlier scans read, by file, for every scan of this process: a design
/// whose file has not changed since is not read again.
struct Memory {
    designs: BTreeMap<String, Remembered>,
    /// Link names kept, all designs together.
    links: usize,
    clock: u64,
}

static MEMORY: Mutex<Memory> = Mutex::new(Memory { designs: BTreeMap::new(), links: 0, clock: 0 });

fn remembered() -> MutexGuard<'static, Memory> {
    MEMORY.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Memory {
    /// The links read from `file` when it was at `version`, if they are kept.
    fn recall(&mut self, file: &str, version: &Version) -> Option<Vec<String>> {
        self.clock += 1;
        let clock = self.clock;
        let kept = self.designs.get_mut(file).filter(|kept| kept.version == *version)?;
        kept.used = clock;
        Some(kept.names.clone())
    }

    /// Keep the links read from `file` at `version`. Past the caps, the designs used least
    /// recently give way until a quarter is free.
    fn keep(&mut self, file: String, version: Version, names: Vec<String>) {
        self.clock += 1;
        self.links = self.links.saturating_add(names.len());
        if let Some(old) = self.designs.insert(file, Remembered { version, names, used: self.clock }) {
            self.links = self.links.saturating_sub(old.names.len());
        }
        if self.designs.len() <= MAX_REMEMBERED && self.links <= MAX_REMEMBERED_LINKS {
            return;
        }
        let mut by_use: Vec<(u64, String)> = self.designs.iter().map(|(file, kept)| (kept.used, file.clone())).collect();
        by_use.sort_unstable();
        for (_, file) in by_use {
            if self.designs.len() <= MAX_REMEMBERED / 4 * 3 && self.links <= MAX_REMEMBERED_LINKS / 4 * 3 {
                break;
            }
            if let Some(gone) = self.designs.remove(&file) {
                self.links = self.links.saturating_sub(gone.names.len());
            }
        }
    }
}

/// Whether a file last written at `modified` was settled when a read started at `started`
/// ([`SETTLED`]). A time ahead of the clock is not.
fn settled(modified: SystemTime, started: SystemTime) -> bool {
    started.duration_since(modified).is_ok_and(|age| age >= SETTLED)
}

/// The links of each of `files`: kept from an earlier scan when the file has not changed since,
/// else read, several at once.
fn read_links(files: Vec<PathBuf>) -> Vec<(PathBuf, LinkRead)> {
    let started = SystemTime::now();
    let versions: Vec<(PathBuf, String, Option<Version>)> = files
        .into_iter()
        .map(|file| {
            let text = show(&file);
            let version = solidcraft_io::design_link_paths_version(&text);
            (file, text, version)
        })
        .collect();
    let mut out = Vec::with_capacity(versions.len());
    let mut missing = Vec::new();
    {
        let mut memory = remembered();
        for (file, text, version) in versions {
            match version.as_ref().and_then(|version| memory.recall(&text, version)) {
                Some(names) => out.push((file, Ok(names))),
                None => missing.push((file, text, version)),
            }
        }
    }
    let read = |text: &str| solidcraft_io::read_design_link_paths(text).map_err(|e| e.to_string());
    let results: Vec<LinkRead> = if missing.len() <= 1 || cfg!(target_arch = "wasm32") {
        missing.iter().map(|(_, text, _)| read(text)).collect()
    } else {
        // The readers keep the caller's folder scope and allowed hosts, and count their reads for it.
        let caller = std::thread::current().id();
        let files = solidcraft_io::vfs::ThreadContext::current();
        let done = solidcraft_kernel::map_on_threads(&missing, READERS, |(_, text, _)| {
            if std::thread::current().id() == caller {
                (read(text), 0)
            } else {
                files.run(|| {
                    let before = solidcraft_io::design_link_reads();
                    let links = read(text);
                    (links, solidcraft_io::design_link_reads().saturating_sub(before))
                })
            }
        });
        done.into_iter()
            .zip(&missing)
            .map(|(done, (_, text, _))| match done {
                Some((links, reads)) => {
                    solidcraft_io::add_design_link_reads(reads);
                    links
                }
                // A reader that was lost: read it here.
                None => read(text),
            })
            .collect()
    };
    let mut kept = Vec::new();
    for ((file, text, version), links) in missing.into_iter().zip(results) {
        if let (Ok(names), Some(version)) = (&links, version)
            && settled(version.0.modified(), started)
        {
            kept.push((text, version, names.clone()));
        }
        out.push((file, links));
    }
    if !kept.is_empty() {
        let mut memory = remembered();
        for (text, version, names) in kept {
            memory.keep(text, version, names);
        }
    }
    out
}

/// The design files a scan reads, in its order, read ahead in batches of [`READ_AHEAD`].
struct Reads {
    ahead: Vec<PathBuf>,
    /// The next of `ahead` the scan asks for.
    next: usize,
    ready: HashMap<PathBuf, LinkRead>,
}

impl Reads {
    /// The links of `file`, the next design the scan reads.
    fn links(&mut self, file: &Path) -> LinkRead {
        if self.ahead.get(self.next).is_some_and(|next| next == file) {
            if !self.ready.contains_key(file) {
                let batch: Vec<PathBuf> = self.ahead.iter().skip(self.next).take(READ_AHEAD).cloned().collect();
                self.ready.extend(read_links(batch));
            }
            self.next += 1;
        }
        match self.ready.remove(file) {
            Some(links) => links,
            None => read_links(vec![file.to_path_buf()]).pop().map_or_else(|| Err("the design was not read".into()), |(_, links)| links),
        }
    }
}

/// A folder listing, or why it failed.
type Listing = std::result::Result<Vec<String>, String>;

/// Folder listings. The look ahead of a scan lists the folders first and keeps what it found
/// (`keep`); the scan then takes each listing once. One not kept is made when asked.
#[derive(Default)]
struct Listings {
    keep: bool,
    kept: HashMap<(String, bool), Listing>,
}

impl Listings {
    /// The files directly in `dir`, or with `folders` its folders.
    fn list(&mut self, dir: &str, folders: bool) -> Listing {
        let key = (dir.to_string(), folders);
        if let Some(found) = self.kept.remove(&key) {
            return found;
        }
        let found = if folders { solidcraft_io::vfs::dirs_in(dir, MAX_FOLDERS) } else { solidcraft_io::vfs::files_in(dir, FILES_PER_FOLDER) };
        let found = found.map_err(|e| e.to_string());
        if self.keep {
            self.kept.insert(key, found.clone());
        }
        found
    }
}

/// Walk the folders under `root` in the scan's order (depth first, by name), giving `design` each
/// design file met until it answers false. The folders that cannot be read and the folder caps
/// reached go into `out`.
fn walk(root: &Path, cmd: &str, listings: &mut Listings, out: &mut Scan, mut design: impl FnMut(PathBuf, &mut Scan) -> bool) -> Result<()> {
    let mut folders = 0usize;
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, level)) = stack.pop() {
        if folders >= MAX_FOLDERS {
            out.truncated = true;
            out.warnings.push(format!("more than {MAX_FOLDERS} folders under the root: the scan stopped, so some designs were not read"));
            break;
        }
        folders += 1;
        let shown = show(&dir);
        let files = match listings.list(&shown, false) {
            Ok(files) => files,
            Err(e) if level == 0 => return Err(bad(cmd, format!("`root` {shown}: {e}"))),
            Err(e) => {
                out.truncated = true;
                out.unreadable(&dir, e);
                continue;
            }
        };
        for file in files {
            let file = PathBuf::from(file);
            if solidcraft_io::is_design_container_path(&file) && !design(file, &mut *out) {
                return Ok(());
            }
        }
        match listings.list(&shown, true) {
            Ok(dirs) if level >= MAX_FOLDER_DEPTH => {
                if !dirs.is_empty() {
                    out.truncated = true;
                    out.warnings.push(format!("folders more than {MAX_FOLDER_DEPTH} levels below the root were not entered"));
                }
            }
            // Folders whose name starts with a dot (`.git`, backups, caches) are not entered.
            Ok(dirs) => stack.extend(
                dirs.into_iter()
                    .rev()
                    .map(PathBuf::from)
                    .filter(|d| !d.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
                    .map(|d| (d, level + 1)),
            ),
            Err(e) => {
                out.truncated = true;
                out.unreadable(&dir, e);
            }
        }
    }
    Ok(())
}

/// Read the link information of every `.sc` design under `root`, within the caps. `link_budget`:
/// the most links followed over the whole scan ([`MAX_TOTAL_LINKS`]).
fn scan(root: &Path, cmd: &str, known: &mut HashMap<PathBuf, PathBuf>, link_budget: usize) -> Result<Scan> {
    // The folders are listed first, for the designs to be read ahead several at once; the scan
    // then goes through the same listings in the same order.
    let mut listings = Listings { keep: true, ..Listings::default() };
    let mut ahead = Vec::new();
    walk(root, cmd, &mut listings, &mut Scan::default(), |file, _| {
        ahead.push(file);
        ahead.len() <= MAX_DESIGNS && !solidcraft_doc::progress::cancelled()
    })?;
    listings.keep = false;
    let mut reads = Reads { ahead, next: 0, ready: HashMap::new() };
    let mut out = Scan::default();
    let mut followed = 0usize;
    walk(root, cmd, &mut listings, &mut out, |file, out| {
        // Every design looked at counts, one that does not read too.
        if out.designs.len() + out.unreadable_count >= MAX_DESIGNS {
            out.truncated = true;
            out.warnings.push(format!("more than {MAX_DESIGNS} designs under the root: the scan stopped, so some were not read"));
            return false;
        }
        if solidcraft_doc::progress::cancelled() {
            out.truncated = true;
            out.warnings.push("the scan was cancelled: some designs were not read".into());
            return false;
        }
        let text = show(&file);
        let mut names = match reads.links(&file) {
            Ok(names) => names,
            Err(e) => {
                out.unreadable(&file, e);
                return true;
            }
        };
        if names.len() > MAX_LINKS {
            out.truncated = true;
            out.warnings.push(format!("{text} names more than {MAX_LINKS} links: only the first were followed"));
            names.truncate(MAX_LINKS);
        }
        // The whole scan follows a bounded number of links: the design that reaches the cap is
        // kept with the links that fit, and no further design is read.
        let over_budget = followed + names.len() > link_budget;
        if over_budget {
            names.truncate(link_budget - followed);
        }
        followed += names.len();
        let links = names
            .iter()
            .map(|name| absolute(&resolve(Some(text.as_str()), name)))
            // A link the caller may not reach is not followed, and nothing asks the disk about it.
            .filter(|link| solidcraft_io::vfs::check_design_path(&show(link), Some(text.as_str())).is_ok())
            .map(|link| key_of(&link, known))
            .collect();
        let key = key_of(&file, known);
        out.designs.push(Design { file, key, links });
        if over_budget {
            out.truncated = true;
            out.warnings
                .push(format!("more than {link_budget} links followed under the root: the scan stopped, so some designs and links were not read"));
            return false;
        }
        true
    })?;
    Ok(out)
}

/// The designs that link the one named `target`, from the designs found.
struct Analysis {
    /// Index into the designs, with its depth, nearest first.
    parents: Vec<(usize, u32)>,
    /// Indices, children before parents, those in or above a cycle last.
    order: Vec<usize>,
    /// How many of the last in `order` are in or above a cycle.
    in_cycle: usize,
    /// Parents beyond `max_depth` exist.
    cut: bool,
}

/// Which designs link `target` (a [`key_of`]) within `max_depth` levels, each once at its
/// shortest depth, and an order that puts every design after the designs it links. Cycle-safe: a
/// design is visited once, and designs that wait on each other come last.
fn analyse(designs: &[Design], target: &Path, max_depth: u32) -> Analysis {
    let mut linked_by: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (i, design) in designs.iter().enumerate() {
        for link in &design.links {
            linked_by.entry(link.as_path()).or_default().push(i);
        }
    }
    let mut depth_of: BTreeMap<usize, u32> = BTreeMap::new();
    let mut cut = false;
    let mut queue: VecDeque<(&Path, u32)> = VecDeque::from([(target, 0)]);
    while let Some((key, depth)) = queue.pop_front() {
        for &i in linked_by.get(key).into_iter().flatten() {
            // The design itself is not its own parent, whatever cycle leads back to it.
            if designs[i].key == target || depth_of.contains_key(&i) {
                continue;
            }
            if depth >= max_depth {
                cut = true;
                continue;
            }
            depth_of.insert(i, depth + 1);
            queue.push_back((designs[i].key.as_path(), depth + 1));
        }
    }
    let by_key: HashMap<&Path, usize> = depth_of.keys().map(|&i| (designs[i].key.as_path(), i)).collect();
    // A design waits for the parents it links; each link inside the set is one wait.
    let mut waiting: HashMap<usize, usize> = depth_of.keys().map(|&i| (i, 0)).collect();
    let mut above: HashMap<usize, Vec<usize>> = HashMap::new();
    for &i in depth_of.keys() {
        for link in &designs[i].links {
            if let Some(&child) = by_key.get(link.as_path()) {
                *waiting.entry(i).or_insert(0) += 1;
                above.entry(child).or_default().push(i);
            }
        }
    }
    let item = |i: usize| (Reverse(depth_of[&i]), show(&designs[i].file), i);
    let mut ready: BTreeSet<(Reverse<u32>, String, usize)> = depth_of.keys().filter(|i| waiting[*i] == 0).map(|&i| item(i)).collect();
    let mut order: Vec<usize> = Vec::with_capacity(depth_of.len());
    while let Some((_, _, i)) = ready.pop_first() {
        order.push(i);
        for &parent in above.get(&i).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(&parent) {
                *count -= 1;
                if *count == 0 {
                    ready.insert(item(parent));
                }
            }
        }
    }
    let done: HashSet<usize> = order.iter().copied().collect();
    let mut stuck: Vec<(u32, String, usize)> =
        depth_of.iter().filter(|(i, _)| !done.contains(*i)).map(|(&i, &d)| (d, show(&designs[i].file), i)).collect();
    stuck.sort();
    let in_cycle = stuck.len();
    order.extend(stuck.into_iter().map(|(_, _, i)| i));
    let mut parents: Vec<(u32, String, usize)> = depth_of.iter().map(|(&i, &d)| (d, show(&designs[i].file), i)).collect();
    parents.sort();
    Analysis { parents: parents.into_iter().map(|(d, _, i)| (i, d)).collect(), order, in_cycle, cut }
}

/// A call's `max_depth`: 1 to 256, default 32.
fn depth_param(p: &Value, cmd: &str) -> Result<u32> {
    match p.get("max_depth") {
        None | Some(Value::Null) => Ok(DEFAULT_DEPTH),
        Some(v) => v
            .as_u64()
            .filter(|d| (1..=u64::from(MAX_DEPTH)).contains(d))
            .and_then(|d| u32::try_from(d).ok())
            .ok_or_else(|| bad(cmd, format!("`max_depth` must be a whole number from 1 to {MAX_DEPTH}"))),
    }
}

/// A call's `path` or `root`: text with something in it, at most 4095 characters.
fn path_param<'a>(p: &'a Value, key: &str, cmd: &str, what: &str) -> Result<&'a str> {
    str_(p, key).filter(|s| !s.trim().is_empty() && s.chars().count() <= 4095).ok_or_else(|| bad(cmd, format!("`{key}` is required: {what}")))
}

/// The file of the design open in `s`. The app runs these commands on a scratch copy of its
/// session, off the window thread: the copy has no `path` of its own, so it is the file of the
/// design it copies.
fn own_file(s: &Session) -> Option<&str> {
    s.path.as_deref().or(s.source_path.as_deref())
}

/// `inspect.where_used` for a design and a folder.
fn find(s: &Session, path: &str, root: &str, max_depth: u32, cmd: &str) -> Result<WhereUsedResult> {
    let target = absolute(Path::new(path));
    let root = absolute(Path::new(root));
    for place in [&target, &root] {
        solidcraft_io::vfs::check_design_path(&show(place), own_file(s)).map_err(|e| bad(cmd, e.to_string()))?;
    }
    let mut known = HashMap::new();
    let scan = scan(&root, cmd, &mut known, MAX_TOTAL_LINKS)?;
    let target_key = key_of(&target, &mut known);
    let found = analyse(&scan.designs, &target_key, max_depth);
    let included: HashMap<&Path, usize> = found.parents.iter().map(|&(i, _)| (scan.designs[i].key.as_path(), i)).collect();
    let name = |link: &Path| -> Option<String> {
        if link == target_key { Some(show(&target)) } else { included.get(link).map(|&i| show(&scan.designs[i].file)) }
    };
    let stuck_from = found.order.len() - found.in_cycle;
    let in_cycle: HashSet<usize> = found.order[stuck_from..].iter().copied().collect();
    let parents = found
        .parents
        .iter()
        .map(|&(i, depth)| {
            let mut uses: Vec<String> = scan.designs[i].links.iter().filter_map(|link| name(link.as_path())).collect();
            uses.sort();
            uses.dedup();
            WhereUsedParent { path: show(&scan.designs[i].file), depth, uses, cycle: in_cycle.contains(&i) }
        })
        .collect();
    let order = found.order.iter().map(|&i| show(&scan.designs[i].file)).collect();
    let mut warnings = scan.warnings;
    if found.cut {
        warnings.push(format!("designs more than {max_depth} level(s) above the design are not listed (max_depth)"));
    }
    if found.in_cycle > 0 {
        warnings.push(format!("{} design(s) link each other in a cycle, or sit above one: they come last in `order`", found.in_cycle));
    }
    Ok(WhereUsedResult {
        path: show(&target),
        root: show(&root),
        parents,
        order,
        scanned: scan.designs.len(),
        truncated: scan.truncated,
        unreadable: scan.unreadable,
        unreadable_count: scan.unreadable_count,
        warnings,
        param_warnings: Vec::new(),
    })
}

fn where_used_command(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.where_used";
    let path = path_param(p, "path", cmd, "the design to look for, a .sc file")?;
    let root = path_param(p, "root", cmd, "the folder to scan for designs that link it")?;
    let max_depth = depth_param(p, cmd)?;
    let found = find(s, path, root, max_depth, cmd)?;
    serde_json::to_value(found).map_err(|e| bad(cmd, e.to_string()))
}

/// The names in a list of text of the reply `r` of `component.update_links`.
fn names(r: &Value, key: &str) -> Vec<String> {
    r.get(key).and_then(Value::as_array).map(|list| list.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

fn failed(step: &mut PropagateStep, error: impl Into<String>) {
    step.status = "failed".into();
    step.error = Some(error.into());
}

fn skipped(step: &mut PropagateStep, error: &str) {
    step.status = "skipped".into();
    step.error = Some(error.into());
}

/// Why a real run would not touch the design at `file`, when it would not: it is the design open
/// in `session`, or another tab or app holds a fresh lock on it (this app's own locks count: the
/// lock file does not say which tab).
fn refusal(session: &Session, file: &str) -> Option<&'static str> {
    if own_file(session).is_some_and(|own| same_file(Path::new(own), Path::new(file))) {
        return Some("this is the design open in the session: update its links there (component.update_links)");
    }
    let now = solidcraft_io::design_lock::now_secs();
    if solidcraft_io::design_lock::read(Path::new(file)).is_some_and(|lock| !lock.is_stale(now) && !lock.owner_is_gone()) {
        return Some("another tab or app has this design open");
    }
    None
}

/// The ids of the features that fail in `s`.
fn failing(s: &Session) -> BTreeSet<u64> {
    s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect()
}

/// The features that fail `after` and did not fail `before`: one that recovers does not make up
/// for another that newly fails.
fn newly_failing(before: &BTreeSet<u64>, after: &BTreeSet<u64>) -> Vec<u64> {
    after.difference(before).copied().collect()
}

/// A session of its own for a design to update, with the caller's preferences and plugin
/// settings as `Session::replace_design` keeps them across designs, and nothing of the caller's
/// design or of a plugin run in progress.
fn work_session(session: &Session) -> Session {
    let mut work = Session::default();
    work.set_validation(session.validation());
    work.set_single_surface_analysis(session.single_surface_analysis);
    work.auto_project = session.auto_project;
    work.project_construction = session.project_construction;
    work.keep_print_faces = session.keep_print_faces;
    work.param_check = session.param_check;
    work.disabled_plugins = session.disabled_plugins.clone();
    work.plugin_limits = session.plugin_limits;
    work.plugin_state = session.plugin_state.clone();
    for package in work.plugin_state.panels.values_mut() {
        for data in package.data.values_mut() {
            *data = Default::default();
        }
    }
    work.plugin_state.ui_caller = None;
    work.plugin_state.link_changes = Default::default();
    work.plugin_state.link_reads = Default::default();
    work.plugin_state.link_read_source = Default::default();
    work
}

/// Open the design at `file` in a session of its own, update its links, and save it when they
/// changed it. `session` is only read (its validation and plugin settings) and never changed.
/// A design that cannot be updated whole (a link it could not read, or features that fail after
/// the update) is not saved and is `failed`. Without `write` (a dry run) everything is done in the
/// session of its own and nothing is saved: the step carries what a real run would find, and its
/// status is `planned` unless it would fail or be skipped.
fn update_parent(session: &Session, file: &str, step: &mut PropagateStep, write: bool) {
    if let Some(why) = refusal(session, file) {
        skipped(step, why);
        return;
    }
    let mut work = work_session(session);
    let opened = match work.execute("doc.open", &json!({"path": file})) {
        Ok(opened) => opened,
        Err(e) => {
            failed(step, format!("could not be opened: {e}"));
            return;
        }
    };
    if opened.get("newer_file").is_some_and(|newer| !newer.is_null()) {
        skipped(step, "saved by a newer SolidCraft: open and update it there");
        return;
    }
    // An importer plugin's code runs only with the user's go, and the app asks for the top-level
    // command alone: a design with such a link is left for component.update_links in the app.
    if work.doc.links.values().any(|link| link.importer.as_ref().is_some_and(|i| !i.is_kicad())) {
        skipped(
            step,
            "a link is read by an importer plugin, whose code runs only with the user's go: update its links in the app (component.update_links)",
        );
        return;
    }
    let errors_before = failing(&work);
    let update = match work.execute("component.update_links", &json!({})) {
        Ok(update) => update,
        Err(e) => {
            failed(step, format!("its links could not be updated: {e}"));
            return;
        }
    };
    step.updated = names(&update, "updated");
    step.unchanged = names(&update, "unchanged");
    step.warnings = names(&update, "warnings");
    let unread: Vec<String> = update
        .get("failed")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|link| {
            let name = link.get("name").and_then(Value::as_str).unwrap_or("?");
            let error = link.get("error").and_then(Value::as_str).unwrap_or("not read");
            format!("link {name} was not read: {error}")
        })
        .collect();
    if !unread.is_empty() {
        step.warnings.extend(unread);
        failed(step, "a link could not be read, so it was not saved: its other links are as they were on disk");
        return;
    }
    let broken = newly_failing(&errors_before, &failing(&work));
    if !broken.is_empty() {
        let ids: Vec<String> = broken.iter().map(u64::to_string).collect();
        failed(
            step,
            format!("updating its links makes {} feature(s) fail that did not before (ids {}), so it was not saved", broken.len(), ids.join(", ")),
        );
        return;
    }
    work.pin_body_names();
    if !step.updated.is_empty() || work.is_dirty() {
        if write {
            match work.execute("file.save", &json!({})) {
                Ok(saved) => step.warnings.extend(names(&saved, "warnings")),
                Err(e) => {
                    failed(step, format!("its links were updated but it could not be saved: {e}"));
                    return;
                }
            }
            step.saved = true;
        }
        if work.provenance_chain.is_some() {
            step.warnings.push(
                if write {
                    "it is a signed design: the saved file is no longer covered by its signature"
                } else {
                    "it is a signed design: the saved file would no longer be covered by its signature"
                }
                .into(),
            );
        }
    }
    step.status = match (write, step.updated.is_empty()) {
        (false, _) => "planned",
        (true, true) => "unchanged",
        (true, false) => "updated",
    }
    .into();
}

fn propagate_command(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.propagate";
    let path = path_param(p, "path", cmd, "the design that changed, a .sc file")?;
    let root = path_param(p, "root", cmd, "the folder to scan for the designs above it")?;
    let max_depth = depth_param(p, cmd)?;
    let dry_run = match p.get("dry_run") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`dry_run` must be true or false")),
    };
    let found = find(s, path, root, max_depth, cmd)?;
    let depths: HashMap<&str, u32> = found.parents.iter().map(|parent| (parent.path.as_str(), parent.depth)).collect();
    let mut warnings = found.warnings.clone();
    let mut steps: Vec<PropagateStep> = found
        .order
        .iter()
        .map(|file| PropagateStep {
            path: file.clone(),
            depth: depths.get(file.as_str()).copied().unwrap_or(0),
            status: "planned".into(),
            updated: Vec::new(),
            unchanged: Vec::new(),
            warnings: Vec::new(),
            saved: false,
            error: None,
        })
        .collect();
    // A dry run goes through the same steps in sessions of their own and saves nothing, so what it
    // shows is what a real run finds (each design read as it is on disk).
    let uses_of: HashMap<&str, &[String]> = found.parents.iter().map(|parent| (parent.path.as_str(), parent.uses.as_slice())).collect();
    // The designs that failed, were skipped or were not reached: those above them are not updated,
    // as they would read them as they are on disk.
    let mut unsound: HashSet<String> = HashSet::new();
    let mut held_back: Vec<String> = Vec::new();
    let mut stopped = false;
    for step in &mut steps {
        if stopped || solidcraft_doc::progress::cancelled() {
            stopped = true;
            skipped(step, "cancelled before it was reached");
            continue;
        }
        let below: Vec<&str> = uses_of
            .get(step.path.as_str())
            .into_iter()
            .flat_map(|uses| uses.iter())
            .map(String::as_str)
            .filter(|used| unsound.contains(*used))
            .collect();
        if !below.is_empty() {
            skipped(
                step,
                &format!("not updated: it links {}, which failed or was not updated, so it would read it as it is on disk", below.join(", ")),
            );
            held_back.push(step.path.clone());
        } else {
            let file = step.path.clone();
            update_parent(s, &file, step, !dry_run);
        }
        if step.status == "failed" || step.status == "skipped" {
            unsound.insert(step.path.clone());
        }
    }
    if stopped {
        warnings.push(if dry_run {
            "the dry run was cancelled: the designs after it stopped were not evaluated".to_string()
        } else {
            "the propagation was cancelled: the designs before it stopped are already saved, those after were not; a dry run shows what is left"
                .to_string()
        });
    }
    if !held_back.is_empty() {
        warnings.push(format!(
            "{} design(s) above a design that failed or was not updated were not updated: {}",
            held_back.len(),
            held_back.join(", ")
        ));
    } else if steps.iter().any(|step| step.status == "failed" || step.status == "skipped") {
        warnings.push("a design that failed or was skipped was left as it is on disk".into());
    }
    if found.unreadable_count > 0 {
        warnings.push(format!(
            "{} design(s) under the root could not be read for their links: one of them may link {} and is not in `steps` (see `unreadable`)",
            found.unreadable_count, found.path
        ));
    }
    let direct = found.parents.iter().filter(|parent| parent.depth == 1).count();
    let result = PropagateResult {
        path: found.path,
        root: found.root,
        dry_run,
        direct,
        transitive: found.parents.len() - direct,
        saved: steps.iter().filter(|step| step.saved).count(),
        problems: steps.iter().filter(|step| step.status == "failed" || step.status == "skipped").count(),
        steps,
        scanned: found.scanned,
        truncated: found.truncated,
        unreadable: found.unreadable,
        unreadable_count: found.unreadable_count,
        warnings,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(result).map_err(|e| bad(cmd, e.to_string()))
}

#[cfg(test)]
#[path = "where_used_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
