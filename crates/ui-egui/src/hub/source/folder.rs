//! A project in a folder on this computer or a share it can reach: its subfolders and the designs,
//! STEP and mesh files they hold.
//!
//! Every location the panel hands back is untrusted: it is a `/`-separated path of plain names
//! under the project folder, and anything else (an absolute path, `..`, a drive, a device name)
//! is refused before the disk is asked ([`parts`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use solidcraft_engine::io::dependencies::{self, Dependency};

use super::{Caps, Conflict, Fetched, Field, FieldKind, Source, SourceContext, SourceError, SourceType};
use crate::hub::tree::{DrawingRef, Form, Format, Kind, NameError, NodeId, Tree, checked};

pub struct FolderType;

const FIELDS: &[Field] = &[Field { key: "path", label: || tr!("hub.field_folder"), kind: FieldKind::Folder, required: true }];

/// Most folders and files one project lists.
const MAX_NODES: usize = 20_000;
/// Most folders a path goes down.
const MAX_DEPTH: usize = 24;
/// The largest design or drawing file read for what it links and draws.
const MAX_READ: u64 = 64 << 20;
/// Most files copied by one copy.
const MAX_COPY: usize = 100_000;

impl SourceType for FolderType {
    fn id(&self) -> &'static str {
        "folder"
    }

    fn label(&self) -> &'static str {
        tr!("hub.source_folder")
    }

    fn icon(&self) -> &'static str {
        "folder"
    }

    fn fields(&self) -> &'static [Field] {
        FIELDS
    }

    fn available(&self) -> bool {
        cfg!(not(target_arch = "wasm32"))
    }

    fn default_name(&self, settings: &BTreeMap<String, String>) -> String {
        let path = settings.get("path").map_or("", String::as_str);
        std::path::Path::new(path.trim()).file_name().map_or_else(|| path.trim().to_string(), |n| n.to_string_lossy().to_string())
    }

    fn create(&self, settings: &BTreeMap<String, String>, context: &SourceContext) -> Result<Arc<dyn Source>, SourceError> {
        let _ = context;
        let path = settings.get("path").map_or("", |p| p.trim());
        if path.is_empty() {
            return Err(SourceError::Setting("path".into()));
        }
        Ok(Arc::new(FolderSource { root: PathBuf::from(path) }))
    }
}

/// The project in the folder `root`.
pub struct FolderSource {
    root: PathBuf,
}

/// Whether `name` is one plain file or folder name: no separator, drive, wildcard or control
/// character, not `.` or `..`, no trailing dot or space, not a Windows device name.
fn plain(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." || name.len() > 255 || name.ends_with(['.', ' ']) {
        return false;
    }
    if name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return false;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ');
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].iter().any(|d| stem.eq_ignore_ascii_case(d))
        || (stem.len() == 4
            && (stem[..3].eq_ignore_ascii_case("COM") || stem[..3].eq_ignore_ascii_case("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    !device
}

/// The names of the `/`-separated `location`, or `None` when it is not a path of plain names.
fn parts(location: &str) -> Option<Vec<&str>> {
    let parts: Vec<&str> = location.split('/').collect();
    parts.iter().all(|p| plain(p)).then_some(parts)
}

fn refused(what: &str) -> SourceError {
    SourceError::Refused(tr!("hub.folder_not_inside", what = what))
}

fn bad_name(name: &str) -> SourceError {
    SourceError::Refused(tr!("hub.folder_bad_name", name = name))
}

fn kept_name(name: &str) -> Result<String, SourceError> {
    checked(name).map_err(|e| match e {
        NameError::Empty | NameError::Invalid | NameError::Hidden | NameError::Taken => bad_name(name),
    })
}

/// The kind of file a project lists, by its extension; `None`: not listed.
fn kind_of(name: &str) -> Option<Kind> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    let ext = ext.as_str();
    if solidcraft_engine::io::DESIGN_EXTS.contains(&ext) {
        Some(Kind::Design { form: None })
    } else if ext == solidcraft_engine::io::DRAWING_EXT {
        Some(Kind::Drawing)
    } else if matches!(ext, "step" | "stp") {
        Some(Kind::Import { format: Format::Step })
    } else if matches!(ext, "stl" | "3mf" | "obj" | "glb" | "gltf") {
        Some(Kind::Import { format: Format::Mesh })
    } else {
        None
    }
}

/// `location` of a child called `name` of the folder at `parent`.
fn join(parent: Option<&str>, name: &str) -> String {
    match parent.filter(|p| !p.is_empty()) {
        Some(parent) => format!("{parent}/{name}"),
        None => name.to_string(),
    }
}

/// Whether `dir` holds an entry called `name` ignoring case (as files are told apart on Windows
/// and macOS), other than the one called exactly `but`.
fn taken(dir: &Path, name: &str, but: Option<&str>) -> bool {
    let key = name.to_lowercase();
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    entries.flatten().any(|e| {
        let found = e.file_name().to_string_lossy().into_owned();
        found.to_lowercase() == key && Some(found.as_str()) != but
    })
}

/// The file of `dir` named `name` but for case, when its name is not exactly `name`.
fn same_but_case(dir: &Path, name: &str) -> Option<PathBuf> {
    let key = name.to_lowercase();
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| {
        let found = e.file_name().to_string_lossy().into_owned();
        (found != name && found.to_lowercase() == key && e.file_type().is_ok_and(|k| k.is_file())).then(|| e.path())
    })
}

/// `stem` with a number when `dir` has `stem.ext` already: `Name`, `Name 2`, `Name 3` ...
fn free_in(dir: &Path, stem: &str, ext: &str) -> String {
    let named = |s: &str| if ext.is_empty() { s.to_string() } else { format!("{s}.{ext}") };
    let mut n = 2;
    let mut free = stem.to_string();
    while taken(dir, &named(&free), None) && n < 10_000 {
        free = format!("{stem} {n}");
        n += 1;
    }
    named(&free)
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A key to find a file by, whatever the spelling of its separators and case.
fn key(path: &Path) -> String {
    dependencies::lexical(path).to_string_lossy().replace('\\', "/").to_lowercase()
}

impl FolderSource {
    /// The folder or file at `location` (not the top).
    fn path_of(&self, location: &str) -> Result<PathBuf, SourceError> {
        let parts = parts(location).ok_or_else(|| refused(location))?;
        Ok(parts.iter().fold(self.root.clone(), |p, part| p.join(part)))
    }

    /// The folder at `location`, the top for `None`; it must be there.
    fn folder_at(&self, location: Option<&str>) -> Result<PathBuf, SourceError> {
        let path = match location.filter(|l| !l.is_empty()) {
            Some(location) => self.path_of(location)?,
            None => self.root.clone(),
        };
        match std::fs::metadata(&path) {
            Ok(m) if m.is_dir() => Ok(path),
            Ok(_) => Err(SourceError::Refused(tr!("hub.folder_not_a_folder", what = location.unwrap_or_default()))),
            Err(_) => Err(SourceError::NotFound(location.unwrap_or_default().to_string())),
        }
    }

    /// Where a file `relative` (a path of plain names) goes under the folder `folder`, and the
    /// folder it goes in, which may not be there yet.
    fn target(&self, folder: Option<&str>, relative: &str) -> Result<(PathBuf, PathBuf), SourceError> {
        let base = match folder.filter(|f| !f.is_empty()) {
            Some(folder) => self.path_of(folder)?,
            None => self.root.clone(),
        };
        let names = parts(relative).ok_or_else(|| refused(relative))?;
        let file = names.iter().fold(base, |p, part| p.join(part));
        let dir = file.parent().map_or_else(|| self.root.clone(), Path::to_path_buf);
        Ok((dir, file))
    }

    fn list(&self) -> Result<Tree, SourceError> {
        let root = std::path::absolute(&self.root).unwrap_or_else(|_| self.root.clone());
        let root = dependencies::lexical(&root);
        if !std::fs::metadata(&root).is_ok_and(|m| m.is_dir()) {
            return Err(SourceError::NotFound(self.root.display().to_string()));
        }
        let mut tree = Tree::new();
        let mut seen = HashSet::from([canonical(&root)]);
        let mut files: Vec<(NodeId, PathBuf)> = Vec::new();
        let mut stack: Vec<(PathBuf, Option<NodeId>, String, usize)> = vec![(root.clone(), None, String::new(), 0)];
        while let Some((dir, parent, rel, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                tree.unread += 1;
                continue;
            };
            let mut entries: Vec<_> = entries.filter_map(|e| e.inspect_err(|_| tree.unread += 1).ok()).collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                if tree.nodes.len() >= MAX_NODES {
                    break;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with(['.', '~']) || !plain(&name) {
                    continue;
                }
                // Links and junctions are followed, as the folder's own files are.
                let Ok(meta) = std::fs::metadata(entry.path()) else {
                    tree.unread += 1;
                    continue;
                };
                let location = join(Some(&rel), &name);
                if meta.is_dir() {
                    if depth + 1 > MAX_DEPTH || !seen.insert(canonical(&entry.path())) {
                        continue;
                    }
                    let id = tree.push(parent, &name, Kind::Folder, &location);
                    if let Some(node) = tree.node_mut(id) {
                        node.modified = meta.modified().ok();
                    }
                    stack.push((entry.path(), Some(id), location, depth + 1));
                } else if meta.is_file() {
                    let Some(kind) = kind_of(&name) else { continue };
                    let stem = Path::new(&name).file_stem().map_or_else(|| name.clone(), |s| s.to_string_lossy().into_owned());
                    let id = tree.push(parent, &stem, kind, &location);
                    if let Some(node) = tree.node_mut(id) {
                        node.modified = meta.modified().ok();
                        node.size = Some(meta.len());
                    }
                    if matches!(kind, Kind::Design { .. } | Kind::Drawing) && meta.len() <= MAX_READ {
                        files.push((id, entry.path()));
                    }
                }
            }
        }
        let ids: HashMap<String, NodeId> = tree.nodes.iter().filter(|n| !n.is_folder()).map(|n| (key(&root.join(&n.location)), n.id)).collect();
        for (id, path) in files {
            let path = dependencies::lexical(&path);
            let is_drawing = tree.node(id).is_some_and(|n| n.kind == Kind::Drawing);
            // A file that can't be read, or that panics the reader, is listed as it is.
            let Ok(Some(read)) = std::panic::catch_unwind(|| inspect(&path, is_drawing)) else { continue };
            let find = |p: &Path| ids.get(&key(p)).copied().filter(|found| *found != id);
            let uses: Vec<NodeId> = read.uses.iter().filter_map(|d| find(&d.path)).collect();
            for drawn in read.drawings {
                let mut targets: Vec<NodeId> = Vec::new();
                for source in drawn.sources {
                    let target = match source {
                        None => (!is_drawing).then_some(id),
                        Some(file) => ids.get(&key(&file)).copied(),
                    };
                    if let Some(target) = target.filter(|t| !targets.contains(t)) {
                        targets.push(target);
                    }
                }
                for target in targets {
                    if let Some(node) = tree.node_mut(target) {
                        node.drawings.push(DrawingRef { name: drawn.name.clone(), design: id });
                    }
                }
            }
            if let Some(node) = tree.node_mut(id) {
                if let (Kind::Design { form }, Some(read_form)) = (&mut node.kind, read.form) {
                    *form = Some(read_form);
                }
                node.uses = uses;
            }
        }
        Ok(tree)
    }
}

/// What a design or drawing file says about itself.
struct Inspected {
    form: Option<Form>,
    /// What it uses: the designs, STEP and mesh files its components link to; the designs a
    /// drawing file draws.
    uses: Vec<Dependency>,
    drawings: Vec<Drawn>,
}

/// One drawing of a file and the design files it draws: `None` is the design file it is kept in.
struct Drawn {
    name: String,
    sources: Vec<Option<PathBuf>>,
}

/// Read the design or drawing file at `path`.
///
/// A design is a part when it places no components, an assembly when it places components and
/// has no body of its own (a feature of the top component that starts a new body), and a unified
/// design when it has both. This reads the saved document only: nothing is evaluated.
fn inspect(path: &Path, is_drawing: bool) -> Option<Inspected> {
    let text = path.to_str()?;
    let bytes = solidcraft_engine::io::vfs::read(text, MAX_READ as usize).ok()?;
    if is_drawing {
        let drawing = solidcraft_engine::io::read_drawing(&bytes).ok()?;
        let uses = dependencies::drawing_dependencies(&drawing, path);
        return Some(Inspected { form: None, uses, drawings: vec![drawn(&drawing, path)] });
    }
    let doc = solidcraft_engine::io::read_design(&bytes).ok()?;
    let placed = !doc.occurrences.is_empty();
    let own = doc.features.iter().any(|f| f.component == 0 && !f.suppressed && f.kind.can_start_component());
    let form = match (placed, own) {
        (true, true) => Form::Unified,
        (true, false) => Form::Assembly,
        (false, _) => Form::Part,
    };
    Some(Inspected {
        form: Some(form),
        uses: dependencies::component_dependencies(&doc, path),
        drawings: doc.drawings.iter().map(|d| drawn(d, path)).collect(),
    })
}

fn drawn(drawing: &solidcraft_engine::doc::drawing::Drawing, file: &Path) -> Drawn {
    Drawn {
        name: drawing.name.clone(),
        sources: drawing
            .sources
            .iter()
            .map(|s| s.path.as_deref().filter(|p| !p.trim().is_empty()).map(|p| dependencies::resolve_link(file, p)))
            .collect(),
    }
}

/// Copy the file or folder `from` to `to` (which isn't there), folders with all they hold. A
/// folder met again on the way down (a link back up) is not entered again.
fn copy_all(from: &Path, to: &Path, ancestors: &mut Vec<PathBuf>, copied: &mut usize) -> Result<(), SourceError> {
    *copied += 1;
    if *copied > MAX_COPY || ancestors.len() > MAX_DEPTH * 2 {
        return Err(SourceError::Refused(tr!("hub.folder_not_inside", what = &from.display().to_string())));
    }
    let meta = std::fs::metadata(from)?;
    if meta.is_file() {
        std::fs::copy(from, to)?;
        return Ok(());
    }
    if !meta.is_dir() {
        return Ok(());
    }
    let real = canonical(from);
    if ancestors.contains(&real) {
        return Ok(());
    }
    std::fs::create_dir(to)?;
    ancestors.push(real);
    for entry in std::fs::read_dir(from)?.flatten() {
        copy_all(&entry.path(), &to.join(entry.file_name()), ancestors, copied)?;
    }
    ancestors.pop();
    Ok(())
}

impl Source for FolderSource {
    fn caps(&self) -> Caps {
        Caps { write: true, versions: false, sync_remote: false, uses: true, drawings: true }
    }

    fn scan(&self) -> Result<Tree, SourceError> {
        self.list()
    }

    fn fetch(&self, location: &str) -> Result<Fetched, SourceError> {
        let path = self.path_of(location)?;
        if path.exists() { Ok(Fetched::Local(path)) } else { Err(SourceError::NotFound(location.to_string())) }
    }

    fn local_root(&self) -> Option<PathBuf> {
        Some(self.root.clone())
    }

    fn create_folder(&self, parent: Option<&str>, name: &str) -> Result<String, SourceError> {
        let name = kept_name(name)?;
        let dir = self.folder_at(parent)?;
        if taken(&dir, &name, None) {
            return Err(SourceError::Exists(name));
        }
        std::fs::create_dir(dir.join(&name))
            .map_err(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { SourceError::Exists(name.clone()) } else { e.into() })?;
        Ok(join(parent, &name))
    }

    fn rename(&self, location: &str, name: &str) -> Result<String, SourceError> {
        let from = self.path_of(location)?;
        let meta = std::fs::metadata(&from).map_err(|_| SourceError::NotFound(location.to_string()))?;
        let mut name = kept_name(name)?;
        let old = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if meta.is_file()
            && let Some(ext) = from.extension().and_then(|e| e.to_str())
        {
            let suffix = format!(".{ext}");
            if !name.to_lowercase().ends_with(&suffix.to_lowercase()) {
                name.push_str(&suffix);
            }
        }
        let dir = from.parent().map_or_else(|| self.root.clone(), Path::to_path_buf);
        let parent = location.rsplit_once('/').map(|(p, _)| p);
        if name == old {
            return Ok(location.to_string());
        }
        if taken(&dir, &name, Some(&old)) {
            return Err(SourceError::Exists(name));
        }
        std::fs::rename(&from, dir.join(&name))?;
        Ok(join(parent, &name))
    }

    fn move_to(&self, location: &str, to: Option<&str>) -> Result<String, SourceError> {
        let from = self.path_of(location)?;
        let meta = std::fs::metadata(&from).map_err(|_| SourceError::NotFound(location.to_string()))?;
        let dir = self.folder_at(to)?;
        if meta.is_dir() && canonical(&dir).starts_with(canonical(&from)) {
            return Err(SourceError::Refused(tr!("hub.folder_into_itself").to_string()));
        }
        let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let parent = location.rsplit_once('/').map(|(p, _)| p);
        if parent.filter(|p| !p.is_empty()) == to.filter(|p| !p.is_empty()) {
            return Ok(location.to_string());
        }
        if taken(&dir, &name, None) {
            return Err(SourceError::Exists(name));
        }
        std::fs::rename(&from, dir.join(&name))?;
        Ok(join(to, &name))
    }

    fn copy(&self, location: &str, to: Option<&str>) -> Result<String, SourceError> {
        let from = self.path_of(location)?;
        let meta = std::fs::metadata(&from).map_err(|_| SourceError::NotFound(location.to_string()))?;
        let dir = self.folder_at(to)?;
        if meta.is_dir() && canonical(&dir).starts_with(canonical(&from)) {
            return Err(SourceError::Refused(tr!("hub.folder_into_itself").to_string()));
        }
        let name = from.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (stem, ext) = if meta.is_dir() {
            (name.clone(), String::new())
        } else {
            let path = Path::new(&name);
            (
                path.file_stem().map_or_else(|| name.clone(), |s| s.to_string_lossy().into_owned()),
                path.extension().map_or_else(String::new, |e| e.to_string_lossy().into_owned()),
            )
        };
        let free = free_in(&dir, &stem, &ext);
        copy_all(&from, &dir.join(&free), &mut Vec::new(), &mut 0)?;
        Ok(join(to, &free))
    }

    fn delete(&self, location: &str) -> Result<(), SourceError> {
        let path = self.path_of(location)?;
        let meta = std::fs::symlink_metadata(&path).map_err(|_| SourceError::NotFound(location.to_string()))?;
        if meta.file_type().is_symlink() {
            // Only the link goes, never what it leads to.
            return std::fs::remove_file(&path).or_else(|_| std::fs::remove_dir(&path)).map_err(Into::into);
        }
        if meta.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) }.map_err(Into::into)
    }

    fn write_file(&self, folder: Option<&str>, relative: &str, from: &Path, conflict: Conflict) -> Result<String, SourceError> {
        let (dir, file) = self.target(folder, relative)?;
        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if taken(&dir, &name, None) && (conflict == Conflict::Refuse || file.is_dir()) {
            return Err(SourceError::Exists(relative.to_string()));
        }
        std::fs::create_dir_all(&dir)?;
        // The file shown as the conflict may differ in case only (`Pin.step` for `pin.step`): that
        // one is replaced, not left beside the new file on a disk that tells case apart.
        let replaced = (conflict == Conflict::Replace).then(|| same_but_case(&dir, &name)).flatten();
        let part = dir.join(format!(".{name}.{}.part", std::process::id()));
        let written = std::fs::copy(from, &part)
            .and_then(|_| replaced.as_ref().map_or(Ok(()), std::fs::remove_file))
            .and_then(|_| std::fs::rename(&part, &file));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&part);
            return Err(e.into());
        }
        Ok(join(folder, relative))
    }

    fn exists(&self, folder: Option<&str>, relative: &str) -> bool {
        self.target(folder, relative).is_ok_and(|(dir, file)| file.file_name().is_some_and(|n| taken(&dir, &n.to_string_lossy(), None)))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
