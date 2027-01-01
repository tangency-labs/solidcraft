//! Filesystem actions for saved designs; they do not edit or replace the current design.
use super::CommandSpec;
use crate::{
    EngineError, Result, Session,
    params::{bad, bool_, str_},
    schema::file_library::{FileListEntry, FileListParams, FileListResult, FileTransferParams, FileTransferResult, FileTrashParams, FileTrashResult},
    schema::{TypedContract, output_schema_for},
};
use serde_json::Value;
use solidcraft_io::vfs::same_file;
use std::path::Path;

const TRANSFER_CONTRACT: TypedContract<FileTransferParams> = TypedContract::new();
const TRASH_CONTRACT: TypedContract<FileTrashParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<FileListParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("file.list", "List Folder", crate::checked!("file.list", list))
        .any_part()
        .icon("open")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<FileListResult>)
        .params("path: folder inside allowed paths; pattern?: wildcard filter (* and ?); limit?: 1..1000 (default 200) → {path, entries: [{name, kind, size?, modified?}], total, truncated}"),
    CommandSpec::new("file.copy", "Copy Design File", crate::checked!("file.copy", copy))
        .icon("copy")
        .noundo()
        .doc_only()
        .contract(&TRANSFER_CONTRACT)
        .output(output_schema_for::<FileTransferResult>)
        .params("path, destination, create_folders?: bool (default false: refuse missing folders; true: create missing parent folders inside allowed paths); copies the saved design without replacing an existing file; rebases linked designs → {path, destination, warnings?}: warnings reports an incomplete link check"),
    CommandSpec::new("file.move", "Move Design File", crate::checked!("file.move", move_file))
        .icon("move")
        .noundo()
        .doc_only()
        .contract(&TRANSFER_CONTRACT)
        .output(output_schema_for::<FileTransferResult>)
        .params("path, destination, create_folders?: bool (default false: refuse missing folders; true: create missing parent folders inside allowed paths); also renames; refuses the current design or its linked files; never replaces an existing file → {path, destination, warnings?}: warnings names each design in the file's old folder, or the folder above it, whose link to the file is now missing, and reports an incomplete link check"),
    CommandSpec::new("file.trash", "Move Design File to Trash", crate::checked!("file.trash", trash))
        .icon("delete")
        .noundo()
        .doc_only()
        .contract(&TRASH_CONTRACT)
        .output(output_schema_for::<FileTrashResult>)
        .params("path; refuses the current design or its linked files; system Trash only, never permanent deletion"),
];

/// One of the two path parameters. The command is not named here: the engine names the one that
/// ran (`Session::execute`, #6651), which is also what the contract check uses.
fn arg<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    str_(p, key).filter(|s| !s.trim().is_empty() && s.len() < 4096 && !s.contains('\0')).ok_or_else(|| bad("", format!("A valid {key} is required")))
}

/// Refuse removal of an open design or a file referenced by its linked components. A link the
/// design-path rules refuse (a network location not allowed, a device) is not compared with the
/// file: it names no file this design may reach, and comparing would ask the disk or the network
/// about it.
pub(crate) fn uses_file(s: &Session, path: &str) -> bool {
    let design = s.path.as_deref();
    s.path.as_deref().is_some_and(|own| same_file(own, path))
        || s.doc.links.values().any(|link| {
            if solidcraft_io::vfs::design_path_refusal(&link.path, design).is_some() {
                return false;
            }
            let link_path = Path::new(&link.path);
            let resolved = if link_path.is_relative() {
                design.and_then(|p| Path::new(p).parent()).unwrap_or_else(|| Path::new(".")).join(link_path)
            } else {
                link_path.to_path_buf()
            };
            resolved.to_str().is_some_and(|p| solidcraft_io::vfs::design_path_refusal(p, design).is_none() && same_file(p, path))
        })
}

fn guard(s: &Session, path: &str) -> Result<()> {
    if uses_file(s, path) {
        return Err(EngineError::Other("Close designs using this file before renaming, moving, or trashing it".into()));
    }
    Ok(())
}

/// How many files a folder may hold, and how many bytes of designs are read, when a move looks
/// for other designs that link the moved file.
const MAX_NEIGHBOUR_FILES: usize = 2000;
const MAX_NEIGHBOUR_SCAN_BYTES: u64 = 256 << 20;

/// The designs beside a file that link it, and whether every one of them was read.
struct Linking {
    /// A linking design, and the whole path its link names.
    designs: Vec<(String, String)>,
    complete: bool,
}

/// The saved designs in the folder of `path`, and in the folder above it, with a component link
/// to `path`. A move reads them before it moves the file: no design that is closed is told
/// otherwise that its link broke (#26388). Only component links are read, as the link cycle check
/// reads them; a link the design-path rules refuse is not followed.
fn designs_linking(path: &str) -> Linking {
    let mut found = Linking { designs: Vec::new(), complete: true };
    let whole = super::design_link::absolute(Path::new(path));
    let Some(folder) = whole.parent() else { return found };
    let mut scan_left = MAX_NEIGHBOUR_SCAN_BYTES;
    for (dir, own) in [(Some(folder), true), (folder.parent(), false)] {
        let Some(dir) = dir.and_then(Path::to_str) else { continue };
        let files = match solidcraft_io::vfs::files_in(dir, MAX_NEIGHBOUR_FILES) {
            Ok(files) => files,
            // The folder above is read when it can be: it may be one this caller cannot list,
            // or a crowded one (a temporary folder) that holds no project.
            Err(_) => {
                found.complete &= !own;
                continue;
            }
        };
        for file in files {
            if !solidcraft_io::is_design_path(&file) || same_file(&file, path) {
                continue;
            }
            let links = match solidcraft_io::read_design_link_paths_file(&file, Some(&file), &mut scan_left) {
                Ok(Some(links)) => links,
                Ok(None) => {
                    found.complete = false;
                    continue;
                }
                // Not a design this build reads: it has no link to break.
                Err(_) => continue,
            };
            let linked = links
                .iter()
                .filter(|link| !link.is_empty() && solidcraft_io::vfs::design_path_refusal(link, Some(&file)).is_none())
                .find_map(|link| {
                    let target = super::design_link::absolute(&super::design_link::resolve(Some(&file), link));
                    let target = target.to_str()?;
                    (solidcraft_io::vfs::design_path_refusal(target, Some(&file)).is_none() && same_file(target, path)).then(|| target.to_owned())
                });
            if let Some(target) = linked {
                found.designs.push((file, target));
            }
        }
    }
    found
}

/// One warning for each design whose link to the moved file now names no file, and one when
/// not every design was read. A link that still finds the file (a rename that only changes the
/// letter case, on a disk that ignores case) is not reported.
fn broken_link_warnings(linking: Linking, path: &str) -> Vec<String> {
    let name = Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path);
    let mut warnings: Vec<String> = linking
        .designs
        .into_iter()
        .filter(|(_, target)| !solidcraft_io::vfs::exists(target))
        .map(|(design, _)| {
            format!("{design} links {name} at its old place, and that link is now missing: open that design and relink it (component.relink)")
        })
        .collect();
    if !linking.complete {
        warnings.push(format!("Not every design beside {name} was checked for a link to it: a design that links it now has a missing link"));
    }
    warnings
}

/// The container for `doc`, the design in `original` with its link paths rewritten: the saved
/// model and pictures the file holds go with it, and its blobs are copied as they are stored.
fn rewritten(doc: &solidcraft_doc::Document, original: &[u8]) -> Result<Vec<u8>> {
    let compression = solidcraft_io::DesignCompression::Fast;
    // Plain JSON under a design's extension holds nothing beside the design.
    let Ok(mut reader) = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(original)) else {
        return Ok(solidcraft_io::write_design_container(doc)?);
    };
    // A signature does not cover the saved model, so opening a signed design never takes it
    // (the rewritten file carries no signature, and would).
    let geometry = if reader.has_provenance() { None } else { reader.geometry() };
    let (preview, thumbnail) = (reader.stored_preview(), reader.thumbnail());
    Ok(solidcraft_io::write_design_container_reusing(doc, compression, preview.as_ref(), geometry.as_ref(), thumbnail.as_deref(), original)?)
}

fn transfer(s: &mut Session, p: &Value, moving: bool) -> Result<Value> {
    let path = arg(p, "path")?;
    let destination = arg(p, "destination")?;
    let create_folders = bool_(p, "create_folders").unwrap_or(false);
    if moving {
        guard(s, path)?;
    }
    if !solidcraft_io::is_design_path(path) || !solidcraft_io::is_design_path(destination) {
        let extensions = solidcraft_io::DESIGN_EXTS.iter().copied().chain(["json"]).map(|ext| format!(".{ext}")).collect::<Vec<_>>().join(", ");
        return Err(bad("", format!("Keep a supported design extension ({extensions})")));
    }
    if create_folders {
        solidcraft_io::vfs::check_new(destination).map_err(|e| EngineError::Other(format!("File operation failed: {e}")))?;
    } else {
        solidcraft_io::vfs::check(destination).map_err(|e| EngineError::Other(format!("File operation failed: {e}")))?;
    }
    let original = solidcraft_io::limits::read(path, solidcraft_io::limits::Kind::Design).map_err(|e| EngineError::Other(e.to_string()))?;
    // Validate before a filesystem mutation, and keep external component links pointing
    // to the same originals when moving a saved assembly to another folder.
    // Its drawings' sources follow the same rule as its component links.
    let doc = solidcraft_io::read_design(&original)?;
    let mut moved = std::borrow::Cow::Borrowed(&doc);
    super::design_link::filed(&mut moved, Some(path), destination);
    let paths = moved.links.values().map(|link| link.path.clone()).collect();
    let complete = super::design_link::check_written_component_cycles(destination, paths, moving.then_some(path))?;
    let contents = if let std::borrow::Cow::Owned(doc) = moved {
        if destination.to_lowercase().ends_with(".json") { solidcraft_io::write_design(&doc)? } else { rewritten(&doc, &original)? }
    } else {
        original.clone()
    };
    let linking = moving.then(|| designs_linking(path));
    solidcraft_io::library_files::transfer_with_options(path, destination, &original, &contents, moving, create_folders)
        .map_err(|e| EngineError::Other(format!("File operation failed: {e}")))?;
    let mut warnings = if complete {
        Vec::new()
    } else {
        let name = Path::new(destination).file_name().and_then(|name| name.to_str()).unwrap_or(destination);
        vec![solidcraft_ui_text::format_with_shared_english("document.link_check_incomplete", &[("name", name)])]
    };
    if let Some(linking) = linking {
        warnings.extend(broken_link_warnings(linking, path));
    }
    let reply = FileTransferResult { path: path.into(), destination: destination.into(), warnings, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}
fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    transfer(s, p, false)
}
fn move_file(s: &mut Session, p: &Value) -> Result<Value> {
    transfer(s, p, true)
}
fn trash(s: &mut Session, p: &Value) -> Result<Value> {
    let path = arg(p, "path")?;
    guard(s, path)?;
    if !solidcraft_io::is_design_path(path) {
        return Err(bad("file.trash", "Choose a design file"));
    }
    solidcraft_io::library_files::trash(path).map_err(|e| EngineError::Other(e.to_string()))?;
    let reply = FileTrashResult { path: path.into(), trashed: true, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

const DEFAULT_LIST_LIMIT: usize = 200;
const MAX_LIST_LIMIT: usize = 1000;
const MAX_LIST_SCAN: usize = 10_000;

/// Case-insensitive glob matcher supporting `*` and `?` in linear time.
fn glob_match(pattern: &[char], text: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_ti) = (None, 0usize);
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star = Some(pi);
            pi += 1;
            match_ti = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            match_ti += 1;
            ti = match_ti;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// Format Unix epoch seconds into `YYYY-MM-DDTHH:MM:SSZ` without external date crates.
fn format_utc_secs(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}Z")
}

fn list(_s: &mut Session, p: &Value) -> Result<Value> {
    let path = arg(p, "path")?;
    let pattern: Option<Vec<char>> = match p.get("pattern") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= 256 && !s.contains('\0') => Some(s.to_lowercase().chars().collect()),
        _ => return Err(bad("", "A valid pattern must be a non-empty string under 257 bytes")),
    };
    let limit = match p.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIST_LIMIT,
        Some(v) => {
            let n = v.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| (1..=MAX_LIST_LIMIT).contains(n));
            n.ok_or_else(|| bad("", "`limit` must be an integer between 1 and 1000"))?
        }
    };
    let (scanned, scan_truncated) =
        solidcraft_io::vfs::list_dir(path, MAX_LIST_SCAN).map_err(|e| EngineError::Other(format!("File operation failed: {e}")))?;
    let mut entries: Vec<FileListEntry> = scanned
        .into_iter()
        .filter(|entry| pattern.as_deref().is_none_or(|pat| glob_match(pat, &entry.name.to_lowercase().chars().collect::<Vec<_>>())))
        .map(|entry| FileListEntry {
            name: entry.name,
            kind: match entry.kind {
                solidcraft_io::vfs::DirEntryKind::Folder => "folder".to_owned(),
                solidcraft_io::vfs::DirEntryKind::File => "file".to_owned(),
            },
            size: entry.size,
            modified: entry.modified_secs.map(format_utc_secs),
        })
        .collect();
    let total = entries.len();
    let truncated = scan_truncated || total > limit;
    entries.truncate(limit);
    let reply = FileListResult { path: path.into(), entries, total, truncated, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    static NEXT_FIXTURE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
            // Clock resolution alone cannot distinguish concurrent test fixtures.
            let serial = NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("solidcraft-library-{}-{nanos}-{serial}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn design(&self, name: &str) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, solidcraft_io::write_design(&solidcraft_doc::Document::new(name)).unwrap()).unwrap();
            path
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn session() -> Session {
        Session::new(solidcraft_doc::Document::new("Unsaved"))
    }

    #[test]
    fn library_case_only_rename_preserves_bytes_and_requested_spelling() {
        let f = Fixture::new();
        let source = f.design("Part.sc");
        let destination = f.0.join("part.sc");
        let before = std::fs::read(&source).unwrap();
        let mut s = session();
        if destination.exists() {
            assert!(s.execute("file.copy", &json!({"path":source,"destination":destination})).is_err());
            assert_eq!(std::fs::read(&source).unwrap(), before);
            std::fs::write(&source, b"newer bytes").unwrap();
            assert!(solidcraft_io::library_files::transfer(source.to_str().unwrap(), destination.to_str().unwrap(), &before, &before, true).is_err());
            assert_eq!(std::fs::read(&source).unwrap(), b"newer bytes");
            std::fs::write(&source, &before).unwrap();
        }
        s.execute("file.move", &json!({"path":source,"destination":destination})).unwrap();
        assert_eq!(std::fs::read(&destination).unwrap(), before);
        let names: Vec<_> = std::fs::read_dir(&f.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(names.contains(&std::ffi::OsString::from("part.sc")));
        assert!(!names.contains(&std::ffi::OsString::from("Part.sc")));
        assert_eq!(names.len(), 1, "successful rename leaves no temporary files");
    }

    #[cfg(unix)]
    #[test]
    fn library_existing_hard_link_is_not_replaced_by_move() {
        let f = Fixture::new();
        let source = f.design("Part.sc");
        let destination = f.0.join("Existing.sc");
        std::fs::hard_link(&source, &destination).unwrap();
        let before = std::fs::read(&source).unwrap();
        assert!(session().execute("file.move", &json!({"path":source,"destination":destination})).is_err());
        assert_eq!(std::fs::read(&source).unwrap(), before);
        assert_eq!(std::fs::read(&destination).unwrap(), before);
    }

    #[test]
    fn library_extension_hint_includes_every_accepted_extension() {
        let f = Fixture::new();
        let source = f.design("Part.sc");
        let error = session().execute("file.copy", &json!({"path":source,"destination":f.0.join("Part.txt")})).unwrap_err().to_string();
        for extension in solidcraft_io::DESIGN_EXTS.iter().copied().chain(["json"]) {
            assert!(error.contains(&format!(".{extension}")), "{error}");
        }
    }

    #[test]
    fn library_copy_move_and_rename_preserve_current_design_and_refuse_overwrites() {
        let f = Fixture::new();
        let original = f.design("Original.solidcraft");
        let copy = f.0.join("Copy.solidcraft");
        let renamed = f.0.join("Renamed.solidcraft");
        let bytes = std::fs::read(&original).unwrap();
        let mut s = session();
        s.execute("solid.box", &json!({"length":10,"width":12,"height":14})).unwrap();
        let before = s.doc.to_json();
        let undo = s.undo.len();
        s.execute("file.copy", &json!({"path":original,"destination":copy})).unwrap();
        assert_eq!(std::fs::read(&original).unwrap(), bytes);
        assert_eq!(std::fs::read(&copy).unwrap(), bytes);
        assert!(s.execute("file.move", &json!({"path":original,"destination":copy})).is_err());
        assert!(original.exists());
        s.execute("file.move", &json!({"path":copy,"destination":renamed})).unwrap();
        assert!(!copy.exists());
        assert_eq!(std::fs::read(&renamed).unwrap(), bytes);
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
        assert!(s.is_dirty());
    }

    #[test]
    fn library_copy_keeps_authored_bytes_and_model_cache_with_a_fresh_session_identity() {
        let f = Fixture::new();
        let source = f.0.join("Source.sc");
        let destination = f.0.join("Copy.sc");
        let mut original = session();
        original.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1})).unwrap();
        let source_bytes = original.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
        std::fs::write(&source, &source_bytes).unwrap();
        session().execute("file.copy", &json!({"path": source, "destination": destination})).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
        let copied_bytes = std::fs::read(&destination).unwrap();
        assert_eq!(copied_bytes, source_bytes);
        let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(copied_bytes)).unwrap();
        let saved = reader.geometry().unwrap();
        let copied = reader.read_document().unwrap();
        let reopened = Session::opened(copied, Some(&saved));
        assert_ne!(reopened.design_token().document_id, original.design_token().document_id);
        assert_eq!(reopened.model.last_recomputed, 0, "the saved model remains adoptable");
    }

    /// A copy or move into another folder rewrites the file for its links' new paths: it keeps the
    /// saved model and the pictures the file had.
    #[test]
    fn library_rebased_copy_keeps_the_saved_model_and_pictures() {
        let f = Fixture::new();
        let part = f.0.join("Part.sc");
        let assembly = f.0.join("Assembly.sc");
        let mut s = session();
        s.execute("solid.box", &json!({"length": 10, "width": 12, "height": 14})).unwrap();
        s.execute("file.save_as", &json!({"path": part})).unwrap();
        let mut top = session();
        top.execute("component.insert_design", &json!({"path": part})).unwrap();
        top.execute("file.save_as", &json!({"path": assembly})).unwrap();
        // Store a preview mesh in it too, as a save of a meshed design does.
        {
            let bytes = std::fs::read(&assembly).unwrap();
            let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(&bytes)).unwrap();
            let (preview, saved, thumbnail) = (reader.preview().unwrap(), reader.geometry().unwrap(), reader.thumbnail().unwrap());
            let doc = reader.read_document().unwrap();
            let fast = solidcraft_io::DesignCompression::Fast;
            let with = solidcraft_io::write_design_container_with_thumbnail(&doc, fast, Some(&preview), Some(&saved), Some(&thumbnail));
            std::fs::write(&assembly, with.unwrap()).unwrap();
        }
        let folder = f.0.join("Project");
        std::fs::create_dir(&folder).unwrap();
        let copy = folder.join("Assembly.sc");
        session().execute("file.copy", &json!({"path": assembly, "destination": copy})).unwrap();
        let read = |path: &std::path::Path| {
            let bytes = std::fs::read(path).unwrap();
            let mut reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(bytes)).unwrap();
            let kept = (reader.has_model_cache(), reader.stored_preview().is_some(), reader.thumbnail());
            (kept, reader.geometry(), reader.read_document().unwrap())
        };
        let (before, _, _) = read(&assembly);
        let (after, saved, doc) = read(&copy);
        assert!(before.0 && before.1 && before.2.is_some(), "{} {}", before.0, before.1);
        assert!(after == before, "model cache {} preview {} thumbnail {}", after.0, after.1, after.2.is_some());
        assert_eq!(doc.links.values().next().unwrap().path, "../Part.sc");
        assert_eq!(Session::opened(doc, saved.as_ref()).model.last_recomputed, 0, "the saved model is adopted");
    }

    /// A signed assembly's saved model is not covered by its signature, so the unsigned file a
    /// copy rewrites holds none of it and opens from its timeline.
    #[test]
    fn library_rebased_copy_of_a_signed_design_drops_its_unsigned_saved_model() {
        use std::io::{Read as _, Write as _};
        let f = Fixture::new();
        let volumes =
            |s: &Session| -> Vec<f64> { s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).collect() };
        // An assembly of a part `height` tall.
        let built = |name: &str, height: u32| {
            let part = f.0.join(format!("{name}.sc"));
            let mut s = session();
            s.execute("solid.box", &json!({"length": 10, "width": 12, "height": height})).unwrap();
            s.execute("file.save_as", &json!({"path": part})).unwrap();
            let mut top = session();
            top.execute("component.insert_design", &json!({"path": part})).unwrap();
            top.execute("file.save_as", &json!({"path": f.0.join(format!("{name}Assembly.sc"))})).unwrap();
            top
        };
        let s = built("Part", 14);
        // The cache shows a part 40 tall, the timeline one 14 tall.
        let other = built("Other", 40);
        let mut saved = s.model.saved(&s.doc).unwrap();
        saved.bodies = other.model.saved(&other.doc).unwrap().bodies;
        let bytes = solidcraft_io::write_design_container_with_cache(&s.doc, solidcraft_io::DesignCompression::Fast, None, Some(&saved)).unwrap();
        // The file as a signed save writes it, as far as opening goes: a provenance entry.
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.start_file("provenance/log.cbor", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"unverified").unwrap();
        zip.finish().unwrap();
        let signed = f.0.join("Signed.sc");
        std::fs::write(&signed, out.into_inner()).unwrap();
        let folder = f.0.join("Project");
        std::fs::create_dir(&folder).unwrap();
        let copy = folder.join("Signed.sc");
        session().execute("file.copy", &json!({"path": signed, "destination": copy})).unwrap();
        let bytes = std::fs::read(&copy).unwrap();
        let reader = solidcraft_io::DesignContainerReader::new(std::io::Cursor::new(bytes)).unwrap();
        assert!(!reader.has_model_cache(), "the unsigned copy holds the cache the signature did not cover");
        let mut opened = session();
        opened.execute("doc.open", &json!({"path": copy})).unwrap();
        assert!(opened.model.recomputed > 0);
        assert_eq!(volumes(&opened), volumes(&s), "the timeline's result, not the cache's");
    }

    #[test]
    fn library_guards_open_and_linked_files_and_rebases_assemblies() {
        let f = Fixture::new();
        let original = f.design("Part.solidcraft");
        let assembly = f.0.join("Assembly.solidcraft");
        let mut doc = solidcraft_doc::Document::new("Assembly");
        doc.links.insert(1, solidcraft_doc::DesignLink { path: "Part.solidcraft".into(), feature: 1, ..Default::default() });
        std::fs::write(&assembly, solidcraft_io::write_design(&doc).unwrap()).unwrap();
        let mut s = session();
        s.path = Some(original.to_string_lossy().into_owned());
        assert!(s.execute("file.move", &json!({"path":original,"destination":f.0.join("Other.solidcraft")})).is_err());
        assert!(s.execute("file.trash", &json!({"path":original})).is_err());
        s.path = Some(assembly.to_string_lossy().into_owned());
        s.doc_mut().links = doc.links.clone();
        assert!(uses_file(&s, original.to_str().unwrap()));
        assert!(s.execute("file.trash", &json!({"path":original})).is_err());
        let destination = f.0.join("Project");
        std::fs::create_dir(&destination).unwrap();
        let moved = destination.join("Assembly.solidcraft");
        let mut other = session();
        other.execute("file.move", &json!({"path":assembly,"destination":moved})).unwrap();
        assert!(!assembly.exists());
        let relocated = solidcraft_io::read_design(&std::fs::read(&moved).unwrap()).unwrap();
        let link = relocated.links.get(&1).unwrap();
        assert_eq!(destination.join(&link.path).canonicalize().unwrap(), original.canonicalize().unwrap());
    }

    /// #26388: a move of a part that a closed assembly links names that assembly in `warnings`.
    #[test]
    fn library_move_names_each_closed_design_whose_link_it_breaks() {
        let f = Fixture::new();
        let parts = f.0.join("parts");
        std::fs::create_dir(&parts).unwrap();
        let part = parts.join("Part.sc");
        std::fs::write(&part, solidcraft_io::write_design(&solidcraft_doc::Document::new("Part")).unwrap()).unwrap();
        let assembly = |path: &std::path::Path, link: &str| {
            let mut doc = solidcraft_doc::Document::new("Assembly");
            doc.links.insert(1, solidcraft_doc::DesignLink { path: link.into(), feature: 1, ..Default::default() });
            std::fs::write(path, solidcraft_io::write_design(&doc).unwrap()).unwrap();
        };
        // One linking design beside the part, one in the folder above, and one that links another file.
        assembly(&parts.join("Beside.sc"), "Part.sc");
        assembly(&f.0.join("Above.sc"), "parts/Part.sc");
        assembly(&parts.join("Other.sc"), "Elsewhere.sc");
        std::fs::write(parts.join("notes.json"), b"not a design").unwrap();
        let mut s = session();
        let warnings = |reply: &Value| -> Vec<String> {
            reply
                .get("warnings")
                .and_then(Value::as_array)
                .map(|w| w.iter().filter_map(|w| w.as_str().map(str::to_owned)).collect())
                .unwrap_or_default()
        };
        // A copy leaves the file where it was: no link breaks.
        let copied = s.execute("file.copy", &json!({"path": part, "destination": parts.join("Copy.sc")})).unwrap();
        assert!(warnings(&copied).is_empty(), "{copied}");
        let moved = s.execute("file.move", &json!({"path": part, "destination": f.0.join("Moved.sc")})).unwrap();
        let told = warnings(&moved);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told.iter().any(|w| w.contains("Beside.sc") && w.contains("Part.sc") && w.contains("component.relink")), "{told:?}");
        assert!(told.iter().any(|w| w.contains("Above.sc")), "{told:?}");
        assert!(!told.iter().any(|w| w.contains("Other.sc") || w.contains("Copy.sc")), "{told:?}");
        // A file no design links moves without a word.
        let quiet = s.execute("file.move", &json!({"path": parts.join("Copy.sc"), "destination": parts.join("Renamed.sc")})).unwrap();
        assert!(warnings(&quiet).is_empty(), "{quiet}");
    }

    /// A link to a network location the user has not allowed (or to a device) is never resolved
    /// to compare it with the file being moved or trashed: on Windows that connects to the host.
    #[test]
    fn library_guard_never_resolves_refused_link_paths() {
        let f = Fixture::new();
        let part = f.design("Part.solidcraft");
        let mut s = session();
        s.path = Some(f.0.join("Assembly.solidcraft").to_string_lossy().into_owned());
        for (id, path) in [(1, r"\\server\share\part.sc"), (2, "//server/share/part.sc"), (3, r"\\?\UNC\server\share\p.sc"), (4, r"\\.\pipe\p.sc")] {
            s.doc_mut().links.insert(id, solidcraft_doc::DesignLink { path: path.into(), feature: 1, ..Default::default() });
        }
        let calls = solidcraft_io::vfs::file_calls();
        assert!(!uses_file(&s, part.to_str().unwrap()));
        // Only the open design itself and the file were resolved: two calls, none for a link.
        assert_eq!(solidcraft_io::vfs::file_calls() - calls, 2, "a refused link path was resolved");
        // A refused file parameter is not resolved either, to compare it with the open design (#27594).
        let calls = solidcraft_io::vfs::file_calls();
        for path in [r"\\server\share\part.sc", "//server/share/part.sc", r"\\.\pipe\p.sc"] {
            assert!(!uses_file(&s, path), "{path}");
        }
        assert_eq!(solidcraft_io::vfs::file_calls(), calls, "a refused file parameter was resolved");
        // An allowed link is still compared, and still guards its file.
        s.doc_mut().links.insert(5, solidcraft_doc::DesignLink { path: "Part.solidcraft".into(), feature: 1, ..Default::default() });
        assert!(uses_file(&s, part.to_str().unwrap()));
    }

    /// The open design is guarded by any spelling of its path, also once its file is gone (the
    /// session still edits it): the same answer the window's tabs give (#27594).
    #[test]
    fn library_guard_matches_the_open_design_by_any_spelling_of_its_path() {
        let f = Fixture::new();
        let mut s = session();
        let gone = f.0.join("Gone.solidcraft");
        s.path = Some(gone.to_string_lossy().into_owned());
        assert!(uses_file(&s, f.0.join("./Gone.solidcraft").to_str().unwrap()));
        assert!(!uses_file(&s, f.0.join("Other.solidcraft").to_str().unwrap()));
    }

    #[test]
    fn library_failed_copy_leaves_sources_and_existing_symlinks_intact() {
        let f = Fixture::new();
        let original = f.design("Part.solidcraft");
        let mut s = session();
        let before = std::fs::read(&original).unwrap();
        assert!(s.execute("file.copy", &json!({"path":original,"destination":f.0.join("missing/Part.solidcraft")})).is_err());
        let invalid = f.0.join("Invalid.solidcraft");
        std::fs::write(&invalid, b"broken").unwrap();
        assert!(s.execute("file.move", &json!({"path":invalid,"destination":f.0.join("Other.solidcraft")})).is_err());
        #[cfg(unix)]
        {
            let symlink = f.0.join("Link.solidcraft");
            std::os::unix::fs::symlink("missing.solidcraft", &symlink).unwrap();
            assert!(s.execute("file.copy", &json!({"path":original,"destination":symlink})).is_err());
            assert!(std::fs::symlink_metadata(&symlink).unwrap().file_type().is_symlink());
        }
        assert_eq!(std::fs::read(&original).unwrap(), before);
        assert_eq!(std::fs::read(&invalid).unwrap(), b"broken");
    }

    #[test]
    fn library_copy_and_move_honor_configured_design_size_limit() {
        use solidcraft_io::limits::{self, FileLimits, GB, MB};
        struct Defaults;
        impl Drop for Defaults {
            fn drop(&mut self) {
                let _ = limits::set_override(None);
                let _ = limits::set_preferred(FileLimits::DEFAULT);
            }
        }
        let _turn = crate::tests::large_step_import::FILE_LIMITS_TURN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _defaults = Defaults;
        assert_eq!(limits::effective(), FileLimits::DEFAULT);
        let f = Fixture::new();
        // Sparse files: nothing is written, and a refusal reads nothing.
        let sparse = |name: &str, len: u64| {
            let path = f.0.join(name);
            std::fs::File::create(&path).unwrap().set_len(len).unwrap();
            path
        };
        let over_default = sparse("OverDefault.sc", 256 * MB + 1);
        let over_raised = sparse("OverRaised.sc", GB + 100 * MB);
        let destination = f.0.join("Copy.sc");
        let mut s = session();
        for command in ["file.copy", "file.move"] {
            let error = s.execute(command, &json!({"path": over_default, "destination": destination})).unwrap_err().to_string();
            assert!(
                error.contains("too large")
                    && error.contains("257 MB")
                    && error.contains("256 MB")
                    && error.contains("design files")
                    && error.contains(limits::how_to_raise()),
                "{command}: {error}"
            );
            assert!(over_default.exists() && !destination.exists(), "{command}");
        }
        limits::set_preferred(FileLimits { design: GB, ..FileLimits::DEFAULT }).unwrap();
        for command in ["file.copy", "file.move"] {
            let error = s.execute(command, &json!({"path": over_default, "destination": destination})).unwrap_err().to_string();
            assert!(!error.contains("too large"), "{command}: {error}");
            assert!(over_default.exists() && !destination.exists(), "{command}");
            let error = s.execute(command, &json!({"path": over_raised, "destination": destination})).unwrap_err().to_string();
            assert!(
                error.contains("too large")
                    && error.contains("1.1 GB")
                    && error.contains("1 GB")
                    && !error.contains("256 MB")
                    && error.contains("design files")
                    && error.contains(limits::how_to_raise()),
                "{command}: {error}"
            );
            assert!(over_raised.exists() && !destination.exists(), "{command}");
        }
    }

    #[test]
    fn library_io_detects_changed_source_without_removing_either_version() {
        let f = Fixture::new();
        let source = f.design("Changed.solidcraft");
        let destination = f.0.join("Copied.solidcraft");
        let original = std::fs::read(&source).unwrap();
        std::fs::write(&source, b"new version").unwrap();
        assert!(solidcraft_io::library_files::transfer(source.to_str().unwrap(), destination.to_str().unwrap(), &original, &original, true).is_err());
        assert_eq!(std::fs::read(source).unwrap(), b"new version");
        assert_eq!(std::fs::read(destination).unwrap(), original);
    }
    #[test]
    #[ignore = "run with isolated XDG_DATA_HOME and SOLIDCRAFT_TEST_TRASH=1 on Linux"]
    fn library_system_trash_preserves_recoverable_contents() {
        assert_eq!(std::env::var("SOLIDCRAFT_TEST_TRASH").as_deref(), Ok("1"));
        let data = std::path::PathBuf::from(std::env::var_os("XDG_DATA_HOME").unwrap());
        assert!(data.starts_with(std::env::temp_dir()));
        let f = Fixture::new();
        let path = f.design("DisposableTrashTest.solidcraft");
        let bytes = std::fs::read(&path).unwrap();
        session().execute("file.trash", &json!({"path":path})).unwrap();
        assert!(!path.exists());
        let trashed = std::fs::read_dir(data.join("Trash/files"))
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("DisposableTrashTest"))
            .unwrap()
            .path();
        assert_eq!(std::fs::read(&trashed).unwrap(), bytes);
        let info = data.join("Trash/info").join(format!("{}.trashinfo", trashed.file_name().unwrap().to_string_lossy()));
        let metadata = std::fs::read_to_string(&info).unwrap();
        assert!(metadata.contains("Path="));
        // Restore the disposable original from the trash payload, proving recoverability.
        std::fs::rename(&trashed, &path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        std::fs::remove_file(info).unwrap();
    }

    #[test]
    fn list_lists_scoped_entries_with_pattern_and_limit() {
        let f = Fixture::new();
        std::fs::create_dir_all(f.0.join("SubFolder")).unwrap();
        f.design("PartA.sc");
        std::fs::write(f.0.join("PartB.step"), b"STEPDATA").unwrap();
        let outside = Fixture::new();
        outside.design("Secret.sc");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.0.join("Secret.sc"), f.0.join("Link.sc")).unwrap();

        let scope = solidcraft_io::vfs::PathScope::new([f.0.clone()]);
        solidcraft_io::vfs::scoped(Some(scope), || {
            let mut s = session();
            let all = s.execute("file.list", &json!({"path": f.0})).unwrap();
            assert_eq!(all["total"], 3);
            assert_eq!(all["truncated"], false);
            assert_eq!(all["entries"][0]["name"], "SubFolder");
            assert_eq!(all["entries"][0]["kind"], "folder");
            assert!(all["entries"][0].get("size").is_none());
            assert_eq!(all["entries"][1]["name"], "PartA.sc");
            assert_eq!(all["entries"][1]["kind"], "file");
            assert_eq!(all["entries"][2]["name"], "PartB.step");
            assert_eq!(all["entries"][2]["size"], 8);
            assert!(all["entries"][2]["modified"].as_str().is_some_and(|m| m.ends_with('Z')));

            let filtered = s.execute("file.list", &json!({"path": f.0, "pattern": "*PARTB*"})).unwrap();
            assert_eq!(filtered["total"], 1);
            assert_eq!(filtered["entries"][0]["name"], "PartB.step");

            let capped = s.execute("file.list", &json!({"path": f.0, "limit": 2})).unwrap();
            assert_eq!(capped["total"], 3);
            assert_eq!(capped["truncated"], true);
            assert_eq!(capped["entries"].as_array().unwrap().len(), 2);

            assert!(s.execute("file.list", &json!({"path": outside.0})).is_err());
            assert!(s.execute("file.list", &json!({"path": f.0.join("PartB.step")})).is_err());
        });
        let _ = std::fs::remove_dir_all(&f.0);
        let _ = std::fs::remove_dir_all(&outside.0);
    }

    #[test]
    fn copy_and_move_create_folders_is_opt_in_and_scoped() {
        let base = Fixture::new();
        let allowed = base.0.join("allowed");
        let outside = base.0.join("outside");
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let bytes = solidcraft_io::write_design(&solidcraft_doc::Document::new("Part")).unwrap();
        let src = allowed.join("Part.sc");
        std::fs::write(&src, &bytes).unwrap();
        let copy_dest = allowed.join("NewVendor").join("Series").join("Copy.sc");
        let move_dest = allowed.join("MovedVendor").join("Series").join("Moved.sc");

        let scope = solidcraft_io::vfs::PathScope::new([allowed.clone()]);
        solidcraft_io::vfs::scoped(Some(scope), || {
            let mut s = session();
            let err = s.execute("file.copy", &json!({"path": src, "destination": copy_dest})).unwrap_err().to_string();
            assert!(err.contains("its folder does not exist"), "{err}");
            assert!(!allowed.join("NewVendor").exists());

            assert!(s.execute("file.copy", &json!({"path": allowed.join("Missing.sc"), "destination": copy_dest, "create_folders": true})).is_err());
            assert!(!allowed.join("NewVendor").exists(), "missing source must not create destination folder");

            assert!(
                s.execute("file.copy", &json!({"path": src, "destination": outside.join("Esc").join("Out.sc"), "create_folders": true})).is_err()
            );
            assert!(!outside.join("Esc").exists());

            s.execute("file.copy", &json!({"path": src, "destination": copy_dest, "create_folders": true})).unwrap();
            assert!(copy_dest.is_file());

            s.execute("file.move", &json!({"path": copy_dest, "destination": move_dest, "create_folders": true})).unwrap();
            assert!(!copy_dest.exists() && move_dest.is_file());
        });
        assert_eq!(format_utc_secs(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_secs(1_700_000_000), "2023-11-14T22:13:20Z");
        let _ = std::fs::remove_dir_all(&base.0);
    }
}
