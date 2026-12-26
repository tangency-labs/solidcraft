//! Split an imported STEP assembly into linked `.sc` files on disk: each leaf product once as a
//! part file, each assembly node as a design that `component.insert_design`s its children. Bodies
//! owned directly by an assembly node stay in that assembly file alongside the child links.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use solidcraft_doc::metadata::Owner;
use solidcraft_doc::{Document, IDENTITY, Mat, Metadata};
use solidcraft_kernel::{ExportBody, StepHeader, step_export_bodies};

use super::StepOptions;
use super::import;
use crate::params::bad;
use crate::{EngineError, Result, Session};

const CMD: &str = "file.split_step";
const STEM_MAX_BYTES: usize = 120;

/// A STEP file the split option applies to (`.step` / `.stp`, or one packed as `.stpZ` or
/// `.step.gz`), not IGES or a native CAD path.
pub(super) fn is_step_file(path: &str) -> bool {
    solidcraft_io::is_step_file_path(path)
}

/// What [`write`] put on disk.
pub(crate) struct Written {
    /// The STEP path as given to the import command.
    pub step_path: String,
    /// The top assembly or the single part file.
    pub root: PathBuf,
    /// Every `.sc` written, root included, in write order.
    pub files: Vec<PathBuf>,
    /// Paths this run created (absent at plan time). Overwritten targets are not listed — callers
    /// that fail after a successful [`write`] must call [`rollback_created`] so only these go.
    pub created: Vec<PathBuf>,
    pub warnings: Vec<String>,
    /// From the STEP header (`file.insert_step`'s `system`).
    pub system: String,
    /// SHA-256 of the STEP file's exact bytes (`file.insert_step`'s `content_sha256`).
    pub content_sha256: String,
    /// What the file states of its parts and materials, and which of it the files keep (`attributes`).
    pub attributes: Option<Value>,
    /// The imported bodies that fell back to open surfaces, as `file.insert_step` replies list them
    /// (`surface_bodies`); empty when none did.
    pub surface_bodies: Vec<Value>,
    /// False when the STEP was a single leaf (one part file). Insert of that root must not pass
    /// `structure: true`: the part file has one Import component, and keeping it would nest it.
    pub assembly: bool,
}

/// Import `path` into a temporary session, then write leaf parts and nested assemblies under
/// `folder`. `overwrite` replaces an existing file of the exact same spelling; a case-only clash
/// with something already in the folder takes a `_N` suffix instead. Without overwrite an existing
/// case-folded name is refused before any write.
pub(super) fn write(path: &str, options: &StepOptions, folder: &Path, overwrite: bool, validation: solidcraft_kernel::Validation) -> Result<Written> {
    if cfg!(target_arch = "wasm32") {
        return Err(bad(CMD, "saving split files needs a disk; it is not available in the web app"));
    }
    if !is_step_file(path) {
        return Err(bad(CMD, "`split_to_files` is for a STEP file (`.step` / `.stp`)"));
    }
    if options.flatten {
        return Err(bad(CMD, "`flatten` and `split_to_files` cannot be used together: flattening removes the assembly tree to split"));
    }
    let folder_text = folder.to_string_lossy();
    refuse_remote_path(&folder_text)?;
    let folder = super::super::design_link::absolute(folder);
    let folder_str = folder.to_string_lossy().into_owned();
    refuse_remote_path(&folder_str)?;
    solidcraft_io::vfs::check_new(&folder_str).map_err(|e| EngineError::Other(format!("{}: {e}", folder.display())))?;

    let mut temp = Session::new(Document::new("split"));
    temp.set_validation(validation);
    // Import without standing up: relative child transforms stay as in the file; `y_up` is baked
    // into the top assembly's child placements (and into a single-product leaf) when that file is written.
    let mut import_options = options.clone();
    import_options.y_up = false;
    // Seed each imported component with the product metadata the file gives it; the split copies
    // it into the `.sc` files it writes.
    import_options.seed_metadata = true;
    let imported = super::add_step(&mut temp, path, None, &import_options, false)?;
    let top = imported["component"].as_u64().ok_or_else(|| EngineError::Other(format!("{path}: the import has no component")))?;
    let system = imported["system"].as_str().unwrap_or("").to_string();
    let content_sha256 = imported["content_sha256"].as_str().unwrap_or("").to_string();
    let attributes = imported.get("attributes").cloned();
    let step_import = imported.get("step_import").cloned();
    let surface_bodies: Vec<Value> = imported["surface_bodies"].as_array().cloned().unwrap_or_default();
    let step_meta = |warnings: Vec<String>| Written {
        step_path: path.to_string(),
        root: PathBuf::new(),
        files: Vec::new(),
        created: Vec::new(),
        warnings,
        system: system.clone(),
        content_sha256: content_sha256.clone(),
        attributes: attributes.clone(),
        surface_bodies: surface_bodies.clone(),
        assembly: false,
    };

    let mut warnings: Vec<String> =
        imported["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    if options.reader == solidcraft_io::StepReader::Cadmpeg {
        warnings.push("the cadmpeg reader does not provide product metadata; the split files have none".into());
    }

    let is_leaf = |doc: &Document, id: u64| children_of(doc, id).is_empty();

    // Unique components under `top`, leaves first (post-order).
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    fn walk(doc: &Document, id: u64, children_of: &dyn Fn(&Document, u64) -> Vec<u64>, seen: &mut HashSet<u64>, order: &mut Vec<u64>) {
        if !seen.insert(id) {
            return;
        }
        for child in children_of(doc, id) {
            walk(doc, child, children_of, seen, order);
        }
        order.push(id);
    }
    walk(&temp.doc, top, &children_of, &mut seen, &mut order);

    // Case-folded names already in the folder (platform-independent: listing, not `exists`).
    let disk_names = folder_entry_names(&folder);

    if order.len() <= 1 && is_leaf(&temp.doc, top) {
        // One product (possibly multi-body): a single part file.
        let stem = file_stem(path, options);
        let out = unique_path(&folder, &stem, overwrite, &HashSet::new(), &disk_names)?;
        let existed = classify_target(&out) == AtTarget::RegularFile;
        ensure_split_folder(&folder)?;
        if let Err(e) = save_leaf(&temp, top, &out, options.y_up, true, step_import.as_ref(), &content_sha256, &mut warnings) {
            if !existed {
                let _ = solidcraft_io::vfs::remove(&out.to_string_lossy());
            }
            return Err(e);
        }
        if imported.get("subcomponents").and_then(Value::as_u64).unwrap_or(0) == 0 {
            warnings.push("the STEP file is not an assembly; one part file was written".into());
        }
        let mut written = step_meta(warnings);
        written.root = out.clone();
        written.files = vec![out.clone()];
        if !existed {
            written.created = vec![out];
        }
        return Ok(written);
    }

    // Resolve every target path before the first save so a collision refuses with nothing written.
    let mut planned: Vec<(u64, PathBuf, bool, bool)> = Vec::new();
    let mut used_names: HashSet<String> = HashSet::new();
    for id in &order {
        let name = temp.doc.components.iter().find(|c| c.id == *id).map(|c| c.name.as_str()).unwrap_or("Part");
        let stem = sanitize_stem(name);
        let out = unique_path(&folder, &stem, overwrite, &used_names, &disk_names)?;
        used_names.insert(name_key(out.file_name().and_then(|s| s.to_str()).unwrap_or("")));
        let existed = classify_target(&out) == AtTarget::RegularFile;
        planned.push((*id, out, is_leaf(&temp.doc, *id), existed));
    }

    ensure_split_folder(&folder)?;

    let mut paths: HashMap<u64, PathBuf> = HashMap::new();
    let mut files = Vec::new();
    let mut created = Vec::new();
    let mut replaced = Vec::new();
    for (id, out, leaf, existed) in &planned {
        if !*existed {
            match classify_target(out) {
                AtTarget::Absent => {}
                AtTarget::RegularFile | AtTarget::Other => {
                    return Err(with_rollback(
                        &created,
                        &replaced,
                        bad(CMD, format!("{} appeared before it could be written; choose another folder or pass overwrite: true", out.display())),
                    ));
                }
            }
            // Before the save: a failed write can still leave a partial file.
            created.push(out.clone());
        } else {
            replaced.push(out.clone());
        }
        let saved = if *leaf {
            save_leaf(&temp, *id, out, false, false, None, &content_sha256, &mut warnings)
        } else {
            let stand_up = options.y_up && *id == top;
            let top_level = *id == top;
            save_assembly(
                &temp,
                *id,
                &paths,
                out,
                stand_up,
                top_level,
                top_level.then_some(step_import.as_ref()).flatten(),
                &content_sha256,
                options.structure,
                &mut warnings,
            )
        };
        if let Err(e) = saved {
            return Err(with_rollback(&created, &replaced, e));
        }
        paths.insert(*id, out.clone());
        files.push(out.clone());
    }

    let root = paths.get(&top).cloned().ok_or_else(|| EngineError::Other("split: missing root file".into()))?;
    let mut written = step_meta(warnings);
    written.root = root;
    written.files = files;
    written.created = created;
    written.assembly = true;
    Ok(written)
}

/// Open/insert parameter helpers: folder from `split_folder` or the STEP file's directory.
pub(super) fn split_folder_of(path: &str, options: &StepOptions) -> Result<PathBuf> {
    let raw = if let Some(folder) = options.split_folder.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        folder.to_string()
    } else {
        Path::new(path).parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| ".".into())
    };
    // Text-only: refuse UNC / device before absolute() or any disk/network probe.
    refuse_remote_path(&raw)?;
    let folder = super::super::design_link::absolute(Path::new(&raw));
    solidcraft_io::vfs::check_new(&folder.to_string_lossy()).map_err(|e| EngineError::Other(format!("{}: {e}", folder.display())))?;
    Ok(folder)
}

fn refuse_remote_path(raw: &str) -> Result<()> {
    match solidcraft_io::vfs::remote(raw) {
        Some(solidcraft_io::vfs::Remote::Network(host)) => Err(bad(CMD, format!("`split_folder` on network location \\\\{host} is not supported"))),
        Some(solidcraft_io::vfs::Remote::Device) => Err(bad(CMD, "`split_folder` names a device or reserved device path")),
        None => Ok(()),
    }
}

fn ensure_split_folder(folder: &Path) -> Result<()> {
    solidcraft_io::vfs::create_new_dir_all(&folder.to_string_lossy()).map_err(|e| EngineError::Other(format!("{}: {e}", folder.display())))
}

fn file_stem(path: &str, options: &StepOptions) -> String {
    if let Some(n) = options.split_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return sanitize_stem(n);
    }
    Path::new(solidcraft_io::step_package::unpacked_name(path))
        .file_stem()
        .map(|s| sanitize_stem(&s.to_string_lossy()))
        .unwrap_or_else(|| "Part".into())
}

/// Safe file-name stem for a product: separators → `_`, drop controls/format/bidi, trim dots and
/// spaces, rename Windows device names with a leading `_`, empty → `Part`.
pub(crate) fn sanitize_stem(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => {
                if out.len() + 1 > STEM_MAX_BYTES {
                    break;
                }
                out.push('_');
            }
            c if c.is_control() || is_format_or_bidi(c) => {}
            '\u{2028}' | '\u{2029}' => {}
            c => {
                let n = c.len_utf8();
                if out.len() + n > STEM_MAX_BYTES {
                    break;
                }
                out.push(c);
            }
        }
    }
    let out = out.trim_matches(|c: char| c.is_whitespace() || c == '.');
    if out.is_empty() || out.chars().all(|c| c == '_') {
        return "Part".into();
    }
    if solidcraft_io::vfs::is_windows_device_name(out) { format!("_{out}") } else { out.to_string() }
}

/// Unicode format / bidi overrides that must not survive into a file name (see ui-egui `clean_name`).
fn is_format_or_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0001}'
            | '\u{E0020}'..='\u{E007F}'
    )
}

/// Case-folded, NFC key so `Gear.sc` and `gear.sc`, `Étagère.sc` and `étagère.sc`, and one name in
/// its composed and decomposed forms collide (Windows / macOS; also within one run on Linux).
fn name_key(name: &str) -> String {
    solidcraft_io::vfs::name_key(name)
}

/// File / directory names already in `folder`, keyed by [`name_key`]. Missing folder → empty.
/// Built once so case clashes are detected the same way on every platform (not via `exists`).
fn folder_entry_names(folder: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return map;
    };
    for entry in entries.flatten() {
        let os_name = entry.file_name();
        let Some(name) = os_name.to_str() else { continue };
        map.entry(name_key(name)).or_insert_with(|| name.to_string());
    }
    map
}

/// What sits at a target path without following links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtTarget {
    Absent,
    RegularFile,
    /// Symlink (live or dangling), directory, FIFO, device, …
    Other,
}

fn classify_target(path: &Path) -> AtTarget {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => AtTarget::Absent,
        Err(_) => AtTarget::Other,
        Ok(meta) if meta.file_type().is_file() => AtTarget::RegularFile,
        Ok(_) => AtTarget::Other,
    }
}

fn refuse_non_regular(path: &Path) -> Result<()> {
    match classify_target(path) {
        AtTarget::Absent | AtTarget::RegularFile => Ok(()),
        AtTarget::Other => {
            Err(bad(CMD, format!("{} is not a regular file (symlink, directory or device); choose another name or folder", path.display())))
        }
    }
}

fn unique_path(folder: &Path, stem: &str, overwrite: bool, reserved: &HashSet<String>, disk_names: &HashMap<String, String>) -> Result<PathBuf> {
    let mut n = 0u32;
    loop {
        let name = if n == 0 { format!("{stem}.sc") } else { format!("{stem}_{n}.sc") };
        n = n.saturating_add(1);
        let key = name_key(&name);
        if reserved.contains(&key) {
            continue;
        }
        if let Some(existing) = disk_names.get(&key) {
            if existing == &name {
                // Exact spelling already on disk.
                if !overwrite {
                    let path = folder.join(&name);
                    return Err(bad(CMD, format!("{} already exists; pass overwrite: true to replace it, or choose another folder", path.display())));
                }
                // overwrite: replace this exact file (fall through to classify).
            } else if !overwrite {
                return Err(bad(
                    CMD,
                    format!(
                        "`{name}` collides with existing `{existing}` (names differ only by letter case); pass overwrite: true to write under another name, or remove the existing file"
                    ),
                ));
            } else {
                // overwrite but different spelling → take a suffix, never replace the other-case file.
                continue;
            }
        }
        let path = folder.join(&name);
        let path_str = path.to_string_lossy();
        solidcraft_io::vfs::check_new(&path_str).map_err(|e| EngineError::Other(format!("{}: {e}", path.display())))?;
        match classify_target(&path) {
            AtTarget::Other => {
                return Err(bad(
                    CMD,
                    format!("{} is not a regular file (symlink, directory or device); choose another name or folder", path.display()),
                ));
            }
            AtTarget::RegularFile if !overwrite => {
                return Err(bad(CMD, format!("{} already exists; pass overwrite: true to replace it, or choose another folder", path.display())));
            }
            AtTarget::RegularFile | AtTarget::Absent => return Ok(path),
        }
    }
}

/// Remove files this split run created. Ignores `NotFound`; returns paths that could not be removed.
pub(crate) fn rollback_created(created: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let mut failures = Vec::new();
    for path in created.iter().rev() {
        match solidcraft_io::vfs::remove(&path.to_string_lossy()) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => failures.push((path.clone(), e.to_string())),
        }
    }
    failures
}

/// After a successful [`write`], if insert/open fails: remove created files and annotate the error.
pub(crate) fn rollback_after(written: &Written, err: EngineError) -> EngineError {
    with_rollback(&written.created, &[], err)
}

/// Remove the files a run created, and say in `err` what was removed, what could not be, and which
/// files the run replaced (overwrite) and kept as written.
pub(crate) fn with_rollback(created: &[PathBuf], replaced: &[PathBuf], err: EngineError) -> EngineError {
    let failures = rollback_created(created);
    let note = cleanup_note(created, replaced, &failures);
    if note.is_empty() { err } else { annotate_cleanup(err, note) }
}

fn brief_names(paths: &[PathBuf]) -> String {
    const MAX: usize = 5;
    let names: Vec<String> = paths.iter().map(|p| p.file_name().and_then(|s| s.to_str()).unwrap_or("?").to_string()).collect();
    if names.len() <= MAX { names.join(", ") } else { format!("{}, and {} more", names[..MAX].join(", "), names.len() - MAX) }
}

fn cleanup_note(created: &[PathBuf], replaced: &[PathBuf], failures: &[(PathBuf, String)]) -> String {
    let mut parts = Vec::new();
    if !created.is_empty() {
        if failures.is_empty() {
            parts.push(format!("Removed {} files created by this run: {}", created.len(), brief_names(created)));
        } else {
            let ok = created.len().saturating_sub(failures.len());
            if ok > 0 {
                parts.push(format!("Removed {ok} files created by this run: {}", brief_names(created)));
            }
            for (path, e) in failures {
                parts.push(format!("Could not remove: {} ({e}); remove it manually", path.display()));
            }
        }
    }
    if !replaced.is_empty() {
        parts.push(format!("Files replaced by this run (overwrite) were kept as written: {}", brief_names(replaced)));
    }
    parts.join(" ")
}

fn annotate_cleanup(err: EngineError, note: String) -> EngineError {
    match err {
        EngineError::BadParams { cmd, msg } => EngineError::BadParams { cmd, msg: format!("{msg}. {note}") },
        other => EngineError::Other(format!("{other}. {note}")),
    }
}

#[cfg(test)]
mod fail_hook {
    use std::cell::Cell;

    use crate::Result;
    use crate::params::bad;

    use super::CMD;

    thread_local! {
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Allow `n` successful saves, then refuse the next.
    pub fn fail_after(n: usize) {
        LEFT.with(|c| c.set(Some(n)));
    }

    pub fn clear() {
        LEFT.with(|c| c.set(None));
    }

    pub fn tick() -> Result<()> {
        LEFT.with(|c| match c.get() {
            None => Ok(()),
            Some(0) => {
                c.set(None);
                Err(bad(CMD, "split test hook: save refused"))
            }
            Some(n) => {
                c.set(Some(n - 1));
                Ok(())
            }
        })
    }
}

/// Test-only: the next split run refuses after `n` successful `save_*` calls.
#[cfg(test)]
pub(crate) fn test_fail_after_saves(n: usize) {
    fail_hook::fail_after(n);
}

#[cfg(test)]
pub(crate) fn test_fail_clear() {
    fail_hook::clear();
}

/// Body names owned by `component` (ownership map first, then model bodies).
/// The components `parent` holds: those made under it, and those it only places, such as a part
/// it shares with a subassembly read before it (#30170).
fn children_of(doc: &Document, parent: u64) -> Vec<u64> {
    // Gathered once: asking the occurrences again for every component is cubic over a big walk.
    let placed: HashSet<u64> = doc.occurrences.iter().filter(|o| o.parent == parent).map(|o| o.component).collect();
    doc.components.iter().filter(|c| c.parent == parent || placed.contains(&c.id)).map(|c| c.id).collect()
}

fn owned_body_names(source: &Session, component: u64) -> Vec<String> {
    let mut body_names: Vec<String> = source.doc.body_components.iter().filter(|(_, c)| **c == component).map(|(n, _)| n.clone()).collect();
    if body_names.is_empty() {
        body_names = source.model.state().bodies.iter().filter(|b| source.doc.model_body_component(b) == component).map(|b| b.name.clone()).collect();
    }
    body_names
}

/// Solids of `component` in its own frame, with optional stand-up turn and body colours.
fn export_owned_bodies<'a>(
    source: &'a Session,
    body_names: &[String],
    stand_up: bool,
    locals: &'a mut Vec<(String, solidcraft_kernel::Body, Option<[f32; 3]>)>,
) -> Result<Vec<ExportBody<'a>>> {
    let turn = if stand_up { Some(super::quarter_turn_x()) } else { None };
    let state = source.model.state();
    for bname in body_names {
        let body = state.body(bname).ok_or_else(|| EngineError::Other(format!("split: missing body {bname}")))?;
        let mut offset = source.doc.body_offsets.get(bname).copied().unwrap_or(IDENTITY);
        if let Some(turn) = turn {
            offset = solidcraft_doc::mat_mul(&turn, &offset);
        }
        let base = body.exchange_body().map_err(|e| EngineError::Other(format!("split: {e}")))?;
        let local = if solidcraft_doc::is_identity(&offset) {
            base.into_owned()
        } else {
            solidcraft_kernel::place_matrix(&base, offset).map_err(|e| EngineError::Other(format!("split: {e}")))?
        };
        let color = source.doc.body_color(body);
        locals.push((bname.clone(), local, color));
    }
    Ok(locals.iter().map(|(n, b, c)| ExportBody { name: n.clone(), body: b, color: *c }).collect())
}

/// Import exported solids into `dest`. `wrap` makes a component named `name` (a leaf part). Without
/// it the Import sits on the design itself, so an assembly file has no extra envelope component.
fn add_exported_bodies(dest: &mut Session, name: &str, export: &[ExportBody<'_>], wrap: bool) -> Result<()> {
    if export.is_empty() {
        return Ok(());
    }
    let header = StepHeader { file_name: format!("{name}.step"), ..Default::default() };
    let step = step_export_bodies(export, &header).map_err(|e| EngineError::Other(format!("split: {e}")))?;
    let sf = solidcraft_io::step_import_feature(step.as_bytes(), &format!("{name}.step")).map_err(|e| EngineError::Other(format!("split: {e}")))?;
    let layers: Vec<Option<String>> = sf.import.bodies.iter().map(|b| b.layer.clone()).collect();
    let materials: Vec<Option<solidcraft_kernel::FileMaterial>> = sf.import.bodies.iter().map(|b| b.material.clone()).collect();
    if wrap {
        let _ = import::add_in_component(
            dest,
            sf.kind,
            name,
            sf.body_names,
            &sf.invisible,
            &layers,
            &materials,
            name,
            import::Tree::Step(&sf.import),
            false,
        )?;
    } else {
        let _ = import::add_into_component(
            dest,
            0,
            None,
            sf.kind,
            name,
            sf.body_names,
            &sf.invisible,
            &layers,
            &materials,
            import::Tree::StepFlat(&sf.import),
            false,
        )?;
    }
    Ok(())
}

/// The product metadata and free properties a split component carries (seeded from the STEP
/// product).
fn product_metadata(source: &Session, component: u64) -> (Metadata, BTreeMap<String, String>) {
    source.doc.components.iter().find(|c| c.id == component).map(|c| (c.metadata.clone(), c.properties.clone())).unwrap_or_default()
}

/// Whether the file `component` is split into keeps its free properties: on the component of a part
/// file, else only in the design's metadata, which has none when they are too large for it.
pub(super) fn keeps_properties(source: &Session, component: u64) -> bool {
    let Some(c) = source.doc.components.iter().find(|c| c.id == component) else { return false };
    c.properties.is_empty()
        || c.metadata.get("step.properties").is_some()
        || (children_of(&source.doc, component).is_empty() && !owned_body_names(source, component).is_empty())
}

/// Put the product's metadata on a split file's design and its own component, and the STEP
/// header on the top-level file.
fn apply_metadata(
    doc: &mut Document,
    component: Option<u64>,
    metadata: &Metadata,
    properties: &BTreeMap<String, String>,
    top_level: Option<(&Value, &str)>,
    warnings: &mut Vec<String>,
) {
    doc.metadata = metadata.clone();
    if !properties.is_empty() && metadata.get("step.properties").is_none() {
        warnings.push(if component.is_some() {
            "the free properties are too large to mirror in the design metadata; they are kept on the component".into()
        } else {
            format!(
                "the free properties of `{}` are too large for the design metadata, and its file has no component for them; they were not kept",
                doc.name
            )
        });
    }
    if let Some(component) = component
        && let Some(c) = doc.components.iter_mut().find(|c| c.id == component)
    {
        c.metadata = metadata.clone();
        c.properties = properties.clone();
    }
    let Some((header, content_sha256)) = top_level else { return };
    add_header_metadata(doc, header, content_sha256, warnings);
}

/// Add the STEP header's author, organization, description (when the product has none) and
/// `step.import` to the top-level design's metadata.
fn add_header_metadata(doc: &mut Document, header: &Value, content_sha256: &str, warnings: &mut Vec<String>) {
    let text = |key: &str| header.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let list = |key: &str| -> String {
        header
            .get(key)
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; "))
            .unwrap_or_default()
    };
    let author = list("authors");
    if !author.is_empty()
        && let Err(e) = doc.metadata.set(Owner::Design, "author", json!(author))
    {
        warnings.push(format!("the STEP header's author was not kept: {e}"));
    }
    let organization = list("organizations");
    if !organization.is_empty()
        && let Err(e) = doc.metadata.set(Owner::Design, "organization", json!(organization))
    {
        warnings.push(format!("the STEP header's organization was not kept: {e}"));
    }
    if doc.metadata.text("description").is_none()
        && let Some(description) = text("description")
        && let Err(e) = doc.metadata.set(Owner::Design, "description", json!(description))
    {
        warnings.push(format!("the STEP header's description was not kept: {e}"));
    }
    let mut import = header.clone();
    if let Some(object) = import.as_object_mut() {
        object.insert("content_sha256".into(), json!(content_sha256));
    }
    if let Err(e) = doc.metadata.set(Owner::Design, "step.import", import) {
        warnings.push(format!("the STEP header was not kept as `step.import`: {e}"));
    }
}

/// Export the component's solids in its own frame and save them as a one-component design.
fn save_leaf(
    source: &Session,
    component: u64,
    out: &Path,
    stand_up: bool,
    top_level: bool,
    step_import: Option<&Value>,
    content_sha256: &str,
    warnings: &mut Vec<String>,
) -> Result<()> {
    #[cfg(test)]
    fail_hook::tick()?;
    refuse_non_regular(out)?;
    let name = source.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_else(|| "Part".into());
    let (metadata, properties) = product_metadata(source, component);
    let header = if top_level { step_import.map(|h| (h, content_sha256)) } else { None };
    let body_names = owned_body_names(source, component);
    if body_names.is_empty() {
        // An empty leaf (product with no solids): still write a named empty design so assemblies can link it.
        let mut part = Session::new(Document::new(&name));
        apply_metadata(part.doc_mut(), None, &metadata, &properties, header, warnings);
        part.execute("file.save_as", &json!({"path": out.to_string_lossy(), "overwrite": true}))?;
        return Ok(());
    }
    let mut locals = Vec::new();
    let export = export_owned_bodies(source, &body_names, stand_up, &mut locals)?;
    let mut part = Session::new(Document::new(&name));
    add_exported_bodies(&mut part, &name, &export, true)?;
    let root = part.doc.components.iter().find(|c| c.parent == 0).map(|c| c.id);
    apply_metadata(part.doc_mut(), root, &metadata, &properties, header, warnings);
    part.execute("file.save_as", &json!({"path": out.to_string_lossy(), "overwrite": true}))?;
    Ok(())
}

/// Write an assembly design: owned bodies stay in the file; children are linked part/assembly files.
fn save_assembly(
    source: &Session,
    component: u64,
    child_files: &HashMap<u64, PathBuf>,
    out: &Path,
    stand_up: bool,
    top_level: bool,
    step_import: Option<&Value>,
    content_sha256: &str,
    structure: bool,
    warnings: &mut Vec<String>,
) -> Result<()> {
    #[cfg(test)]
    fail_hook::tick()?;
    refuse_non_regular(out)?;
    let name = source.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_else(|| "Assembly".into());
    let (metadata, properties) = product_metadata(source, component);
    let mut asm = Session::new(Document::new(&name));
    // So insert_design stores paths relative to this file's folder.
    asm.path = Some(out.to_string_lossy().into_owned());

    // Bodies owned by this assembly node (not by a child leaf) stay in this file, on the design
    // itself: the file *is* the assembly, so there is no extra component named after the product.
    let body_names = owned_body_names(source, component);
    if !body_names.is_empty() {
        let mut locals = Vec::new();
        let export = export_owned_bodies(source, &body_names, stand_up, &mut locals)?;
        add_exported_bodies(&mut asm, &name, &export, false)?;
    }
    let header = if top_level { step_import.map(|h| (h, content_sha256)) } else { None };
    apply_metadata(asm.doc_mut(), None, &metadata, &properties, header, warnings);

    let turn = if stand_up { Some(super::quarter_turn_x()) } else { None };
    // Direct child placements: occurrences whose parent component is `component`.
    let mut placements: Vec<(u64, Mat, Option<String>)> = source
        .doc
        .occurrences
        .iter()
        .filter(|o| o.parent == component)
        .map(|o| {
            let mut t = o.transform;
            if let Some(turn) = turn {
                t = solidcraft_doc::mat_mul(&turn, &t);
            }
            (o.component, t, Some(o.name.clone()))
        })
        .collect();
    // Stable order: by child component id, then transform bits.
    placements.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| format!("{:?}", a.1).cmp(&format!("{:?}", b.1))));

    for (child, transform, occ_name) in placements {
        let file = child_files.get(&child).ok_or_else(|| EngineError::Other(format!("split: no file for component {child}")))?;
        // Absolute path: `insert_design` resolves relative paths from the process cwd. Saving the
        // assembly rewrites links relative to this file's folder. `matrix` is the 3×4 form
        // insert_design takes (columns of the document Mat), not the Mat JSON shape. `parent: 0`
        // keeps children on the design, not under an envelope component.
        let mut params = json!({
            "path": file.to_string_lossy(),
            "reuse": true,
            "matrix": matrix_param(&transform),
            "parent": 0,
        });
        // A leaf part file has one Import component; keeping it would nest that envelope inside
        // the link. Only a child that is itself an assembly gets `structure`.
        let child_is_assembly = !children_of(&source.doc, child).is_empty();
        if structure && child_is_assembly {
            params["structure"] = json!(true);
        }
        if let Some(n) = occ_name.filter(|n| !n.is_empty()) {
            params["name"] = json!(n);
        }
        asm.execute("component.insert_design", &params)?;
    }
    asm.execute("file.save_as", &json!({"path": out.to_string_lossy(), "overwrite": true}))?;
    Ok(())
}

/// Parse split-related keys shared by `doc.open` and `file.insert_step`.
pub(super) fn read_split_flags(p: &Value, cmd: &str, options: &mut StepOptions) -> Result<bool> {
    options.split_to_files = match p.get("split_to_files") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(bad(cmd, "`split_to_files` must be a boolean")),
    };
    options.split_folder = match p.get("split_folder") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err(bad(cmd, "`split_folder` must be a folder path")),
    };
    if let Some(Value::String(n)) = p.get("name") {
        options.split_name = Some(n.clone());
    }
    if options.split_to_files && options.flatten {
        return Err(bad(cmd, "`flatten` and `split_to_files` cannot be used together: flattening removes the assembly tree to split"));
    }
    options.structure = match p.get("structure") {
        None | Some(Value::Null) => options.split_to_files,
        Some(Value::Bool(v)) => *v,
        Some(_) => return Err(bad(cmd, "`structure` must be a boolean")),
    };
    if options.structure && !options.split_to_files {
        return Err(bad(cmd, "`structure` is for `split_to_files`: it keeps each linked assembly's components"));
    }
    Ok(options.split_to_files)
}

pub(super) fn read_overwrite(p: &Value, cmd: &str) -> Result<bool> {
    match p.get("overwrite") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(v)) => Ok(*v),
        Some(_) => Err(bad(cmd, "`overwrite` must be a boolean")),
    }
}

/// `component.insert_design`'s `matrix`: row-major 3×4 whose rows are the document Mat's columns
/// (translation from the last row).
fn matrix_param(m: &Mat) -> Value {
    json!([m[0][0], m[1][0], m[2][0], m[3][0], m[0][1], m[1][1], m[2][1], m[3][1], m[0][2], m[1][2], m[2][2], m[3][2],])
}

/// Enrich a command reply with the files written by a split.
pub(super) fn annotate(reply: &mut Value, written: &Written) {
    reply["split_root"] = json!(written.root.to_string_lossy());
    reply["split_files"] = json!(written.files.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>());
    if let Some(attributes) = &written.attributes {
        reply["attributes"] = attributes.clone();
    }
    if !written.surface_bodies.is_empty() {
        reply["surface_bodies"] = json!(written.surface_bodies);
    }
    if !written.warnings.is_empty() {
        match reply.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(list) => list.extend(written.warnings.iter().cloned().map(Value::from)),
            None => reply["warnings"] = json!(written.warnings),
        }
    }
}

/// Shape an `insert_design` reply as `file.insert_step`'s: the STEP path and digest, not the
/// linked `.sc`, and the required `system` / `content_sha256` fields.
fn as_step_inserted(reply: &mut Value, written: &Written) {
    reply["path"] = json!(written.step_path);
    reply["system"] = json!(written.system);
    reply["content_sha256"] = json!(written.content_sha256);
    // `file.insert_step` callers and the envelope helper look for `component_name`.
    if reply.get("component_name").is_none()
        && let Some(name) = reply.get("name").cloned()
    {
        reply["component_name"] = name;
    }
}

/// Insert the split root into `s` via `component.insert_design`.
pub(super) fn insert_root(s: &mut Session, written: &Written, name: Option<&str>, matrix: Option<Mat>, structure: bool) -> Result<Value> {
    let mut params = json!({
        "path": written.root.to_string_lossy(),
        "reuse": false,
    });
    if structure && written.assembly {
        params["structure"] = json!(true);
    }
    if let Some(n) = name.map(str::trim).filter(|n| !n.is_empty()) {
        params["name"] = json!(n);
    }
    if let Some(m) = matrix {
        params["matrix"] = matrix_param(&m);
    }
    let mut out = s.execute("component.insert_design", &params)?;
    as_step_inserted(&mut out, written);
    annotate(&mut out, written);
    Ok(out)
}

#[cfg(test)]
mod sanitize_tests {
    use super::sanitize_stem;

    #[test]
    fn reserved_windows_devices_get_a_leading_underscore() {
        for name in ["CON", "con", "Nul", "PRN", "AUX", "COM1", "com9", "LPT1", "lpt9", "NUL.v2", "Com1 .x", "CONIN$", "COM¹"] {
            let s = sanitize_stem(name);
            assert!(s.starts_with('_'), "{name} → {s}");
            assert!(!solidcraft_io::vfs::is_windows_device_name(&s), "{name} → {s} still a device");
        }
    }

    #[test]
    fn near_miss_device_names_are_unchanged() {
        for name in ["CONSOLE", "COM10", "COM", "LPT", "Bracket-CON", "_CON", "v2.NUL"] {
            assert_eq!(sanitize_stem(name), name, "{name}");
        }
    }

    #[test]
    fn leading_dots_and_format_chars_are_stripped() {
        assert_eq!(sanitize_stem(".hidden"), "hidden");
        assert_eq!(sanitize_stem("...x"), "x");
        assert_eq!(sanitize_stem(".NUL"), "_NUL");
        assert_eq!(sanitize_stem("."), "Part");
        assert_eq!(sanitize_stem(".."), "Part");
        assert_eq!(sanitize_stem(&format!("a{}b", '\u{202E}')), "ab");
        assert_eq!(sanitize_stem("\u{202E}"), "Part");
        assert_eq!(sanitize_stem("a/b\\c:d"), "a_b_c_d");
        assert_eq!(sanitize_stem("name. "), "name");
        assert_eq!(sanitize_stem("bell\u{7}x"), "bellx");
    }

    #[test]
    fn long_names_are_capped() {
        let long = "a".repeat(200);
        let s = sanitize_stem(&long);
        assert!(s.len() <= 120, "{s}");
        assert_eq!(s, "a".repeat(120));
        // Format chars drop out; what remains is a device name and is still prefixed.
        let s = sanitize_stem(&format!("{}NUL", "\u{202E}".repeat(10)));
        assert_eq!(s, "_NUL");
    }
}
