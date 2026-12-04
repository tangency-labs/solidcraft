//! Filesystem actions for saved designs; they do not edit or replace the current design.
use super::CommandSpec;
use crate::{
    EngineError, Result, Session,
    params::{bad, str_},
    schema::file_library::{FileTransferParams, FileTransferResult, FileTrashParams, FileTrashResult},
    schema::{TypedContract, output_schema_for},
};
use serde_json::Value;
use std::path::Path;

const TRANSFER_CONTRACT: TypedContract<FileTransferParams> = TypedContract::new();
const TRASH_CONTRACT: TypedContract<FileTrashParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("file.copy", "Copy Design File", crate::checked!("file.copy", copy))
        .icon("copy")
        .noundo()
        .doc_only()
        .contract(&TRANSFER_CONTRACT)
        .output(output_schema_for::<FileTransferResult>)
        .params("path, destination; copies the saved design without replacing an existing file; rebases linked designs → {path, destination, warnings?}: warnings reports an incomplete link check"),
    CommandSpec::new("file.move", "Move Design File", crate::checked!("file.move", move_file))
        .icon("move")
        .noundo()
        .doc_only()
        .contract(&TRANSFER_CONTRACT)
        .output(output_schema_for::<FileTransferResult>)
        .params("path, destination; also renames; refuses the current design or its linked files; never replaces an existing file → {path, destination, warnings?}: warnings reports an incomplete link check"),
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

pub(crate) fn same_file(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let (Ok(a), Ok(b)) = (solidcraft_io::vfs::canonicalize(a), solidcraft_io::vfs::canonicalize(b)) {
        return a == b;
    }
    false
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

fn transfer(s: &mut Session, p: &Value, moving: bool) -> Result<Value> {
    let path = arg(p, "path")?;
    let destination = arg(p, "destination")?;
    if moving {
        guard(s, path)?;
    }
    if !solidcraft_io::is_design_path(path) || !solidcraft_io::is_design_path(destination) {
        let extensions = solidcraft_io::DESIGN_EXTS.iter().copied().chain(["json"]).map(|ext| format!(".{ext}")).collect::<Vec<_>>().join(", ");
        return Err(bad("", format!("Keep a supported design extension ({extensions})")));
    }
    solidcraft_io::vfs::check(destination).map_err(|e| EngineError::Other(format!("File operation failed: {e}")))?;
    let original = solidcraft_io::vfs::read(path, solidcraft_io::MAX_DESIGN_BYTES).map_err(|e| EngineError::Other(e.to_string()))?;
    // Validate before a filesystem mutation, and keep external component links pointing
    // to the same originals when moving a saved assembly to another folder.
    // Its drawings' sources follow the same rule as its component links.
    let doc = solidcraft_io::read_design(&original)?;
    let mut moved = std::borrow::Cow::Borrowed(&doc);
    super::design_link::filed(&mut moved, Some(path), destination);
    let paths = moved.links.values().map(|link| link.path.clone()).collect();
    let complete = super::design_link::check_written_component_cycles(destination, paths, moving.then_some(path))?;
    let contents = if let std::borrow::Cow::Owned(doc) = moved {
        if destination.to_lowercase().ends_with(".json") { solidcraft_io::write_design(&doc)? } else { solidcraft_io::write_design_container(&doc)? }
    } else {
        original.clone()
    };
    solidcraft_io::library_files::transfer(path, destination, &original, &contents, moving)
        .map_err(|e| EngineError::Other(format!("File operation failed: {e}")))?;
    let warnings = if complete {
        Vec::new()
    } else {
        let name = Path::new(destination).file_name().and_then(|name| name.to_str()).unwrap_or(destination);
        vec![solidcraft_ui_text::format_with_shared_english("document.link_check_incomplete", &[("name", name)])]
    };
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
        // An allowed link is still compared, and still guards its file.
        s.doc_mut().links.insert(5, solidcraft_doc::DesignLink { path: "Part.solidcraft".into(), feature: 1, ..Default::default() });
        assert!(uses_file(&s, part.to_str().unwrap()));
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
}
