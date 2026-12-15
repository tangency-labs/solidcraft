//! UIKit Files-provider import/export and activity sheets, keeping model I/O on local copies.
use std::cell::RefCell;
use std::collections::HashSet;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::task::{Context, Poll, Wake, Waker};

use solidcraft_engine::Session;
use solidcraft_ui_egui::{FilePickerFuture, Services, tr, ui_kit};

type NativeFuture = Pin<Box<dyn Future<Output = Result<Option<PathBuf>, String>>>>;
struct Transfer {
    future: NativeFuture,
    answer: Sender<Result<(), String>>,
    discard_directory: Option<PathBuf>,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        if let Some(directory) = &self.discard_directory {
            // Only the fresh private reservation created by prepare_save belongs to us.
            let _ = std::fs::remove_dir_all(directory);
        }
    }
}
struct NameRequest {
    name: String,
    extension: Option<String>,
    answer: Sender<Option<String>>,
}
#[derive(Default)]
struct State {
    scene: Option<String>,
    name: Option<NameRequest>,
    selected: HashSet<String>,
    transfers: Vec<Transfer>,
    error: Option<String>,
    guarded_path: Option<(String, bool)>,
}

#[derive(Clone)]
pub struct Files {
    documents: PathBuf,
    state: Rc<RefCell<State>>,
    ctx: egui::Context,
}

struct Repaint(egui::Context);
impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

impl Files {
    pub fn new(documents: PathBuf, ctx: egui::Context) -> Self {
        Self { documents, state: Rc::new(RefCell::new(State::default())), ctx }
    }

    /// Keep model writes in the private working store. UIKit alone publishes export copies.
    /// The engine carries this check into worker snapshots, opened documents and other tabs.
    pub fn configure_session(&self, session: &mut Session) {
        let directory = self.documents.clone();
        let previous = session.command_check();
        session.set_command_check(Some(Arc::new(move |id, params, session| {
            if let Some(check) = &previous {
                check(id, params, session)?;
            }
            check_write(&directory, id, params, session)
        })));
        self.guard_session(session);
    }

    /// Older versions kept working files in public Documents. Preserve those originals and
    /// let the existing Save Copy flow ask for a new name and an explicit Files destination.
    pub fn guard_session(&self, session: &mut Session) {
        let Some(path) = session.path.as_deref() else { return };
        let mut state = self.state.borrow_mut();
        if let Some((old, private)) = &state.guarded_path
            && old == path
        {
            if !private {
                session.read_only = true;
            }
            return;
        }
        let private = private_path(&self.documents, Path::new(path));
        if !private {
            session.read_only = true;
        }
        state.guarded_path = Some((path.to_owned(), private));
    }

    /// Bind all native sheets to the initiating UIKit scene, never another active window.
    #[cfg(target_os = "ios")]
    pub fn set_scene(&self, scene: String) {
        self.state.borrow_mut().scene = Some(scene);
    }

    pub fn services(&self) -> Services {
        let open = self.clone();
        let file = self.clone();
        let save = self.clone();
        let finish = self.clone();
        let share = self.clone();
        Services {
            graphics_backend: Some("metal"),
            pick_open: Some(Box::new(move |filters| {
                let extensions = solidcraft_ui_egui::OpenFilter::every(filters);
                let extensions: Vec<_> = extensions.iter().map(String::as_str).collect();
                open.pick_open(&extensions)
            })),
            pick_file: Some(Box::new(move |_, extensions| file.pick_open(extensions))),
            pick_save: Some(Box::new(move |name, extensions| save.pick_save(name, extensions))),
            finish_saved_file: Some(Box::new(move |path| finish.publish(path))),
            share_file: Some(Box::new(move |path| share.transfer(path, true))),
            #[cfg(target_os = "ios")]
            clipboard_image_png: Some(Box::new(winit::platform::ios::clipboard::image_png)),
            ..Services::default()
        }
    }

    fn pick_open(&self, extensions: &[&str]) -> FilePickerFuture {
        let future = self
            .state
            .borrow()
            .scene
            .as_deref()
            .ok_or_else(|| "No UIKit scene is bound to this document".to_string())
            .and_then(|scene| native_import(scene, extensions, &self.documents));
        let files = self.clone();
        Box::pin(async move {
            let result = match future {
                Ok(future) => future.await,
                Err(error) => Err(error),
            };
            match result {
                Ok(path) => path.map(|path| path.to_string_lossy().into_owned()),
                Err(error) => {
                    files.error(error);
                    None
                }
            }
        })
    }

    fn pick_save(&self, name: &str, extensions: &[&str]) -> FilePickerFuture {
        // The native export picker needs complete bytes. Prepare only a private, fresh local
        // destination now; save_job acknowledges Save only after the later Files operation ends.
        let (answer, receiver) = mpsc::channel();
        self.state.borrow_mut().name = Some(NameRequest { name: name.into(), extension: extensions.first().map(|e| (*e).into()), answer });
        self.ctx.request_repaint();
        Box::pin(std::future::poll_fn(move |_| match receiver.try_recv() {
            Ok(path) => Poll::Ready(path),
            Err(mpsc::TryRecvError::Disconnected) => Poll::Ready(None),
            Err(mpsc::TryRecvError::Empty) => Poll::Pending,
        }))
    }

    fn prepare_save(&self, name: &str, extension: Option<&str>) -> Result<String, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
        let directory = self.documents.join(format!("Saved-{stamp}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        let path = save_path(&directory, name, extension).map_err(|()| "The file name is invalid")?;
        std::fs::create_dir_all(&self.documents).map_err(|e| e.to_string())?;
        std::fs::create_dir(&directory).map_err(|e| e.to_string())?;
        if !available(&path) {
            return Err("The local save destination already exists".into());
        }
        let path = path.to_str().ok_or("The save path is not valid Unicode")?.to_owned();
        let mut state = self.state.borrow_mut();
        // Old failed commands never publish; only pending picker choices can reach this hook.
        if state.selected.len() >= 64 {
            state.selected.clear();
        }
        state.selected.insert(path.clone());
        Ok(path)
    }

    fn publish(&self, path: &str) -> Option<Receiver<Result<(), String>>> {
        // Some exporters change an offered extension (for example JSON to .scdwg). Each
        // interactive choice has a private directory, so match that reservation as well.
        let parent = Path::new(path).parent()?;
        let selected = self.state.borrow().selected.iter().find(|selected| Path::new(selected).parent() == Some(parent)).cloned()?;
        self.state.borrow_mut().selected.remove(&selected);
        Some(self.transfer(path, false))
    }

    fn transfer(&self, path: &str, share: bool) -> Receiver<Result<(), String>> {
        let (answer, receiver) = mpsc::channel();
        let discard_directory = (!share).then(|| Path::new(path).parent().map(Path::to_path_buf)).flatten();
        let future = self
            .state
            .borrow()
            .scene
            .as_deref()
            .ok_or_else(|| "No UIKit scene is bound to this document".to_string())
            .and_then(|scene| native_transfer(scene, Path::new(path), share));
        match future {
            Ok(future) => self.state.borrow_mut().transfers.push(Transfer { future, answer, discard_directory }),
            Err(error) => {
                if let Some(directory) = discard_directory {
                    let _ = std::fs::remove_dir_all(directory);
                }
                let _ = answer.send(Err(error));
            }
        }
        self.ctx.request_repaint();
        receiver
    }

    fn error(&self, error: String) {
        self.state.borrow_mut().error = Some(error);
        self.ctx.request_repaint();
    }

    /// The app reports picker startup/provider failures through its ordinary status UI.
    pub fn take_error(&self) -> Option<String> {
        self.state.borrow_mut().error.take()
    }

    /// Poll native completion futures; callbacks wake egui, with a bounded fallback for UIKit.
    pub fn show(&self) {
        self.name_sheet();
        let waker = Waker::from(Arc::new(Repaint(self.ctx.clone())));
        let mut cx = Context::from_waker(&waker);
        let mut state = self.state.borrow_mut();
        let mut index = 0;
        while index < state.transfers.len() {
            match state.transfers[index].future.as_mut().poll(&mut cx) {
                Poll::Pending => index += 1,
                Poll::Ready(result) => {
                    let mut transfer = state.transfers.remove(index);
                    let result = result.and_then(|path| path.map(|_| ()).ok_or_else(|| "Export or sharing cancelled".into()));
                    if result.is_ok() {
                        transfer.discard_directory = None;
                    }
                    let _ = transfer.answer.send(result);
                    self.ctx.request_repaint();
                }
            }
        }
        if !state.transfers.is_empty() {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn name_sheet(&self) {
        let answered = {
            let mut state = self.state.borrow_mut();
            let Some(request) = state.name.as_mut() else { return };
            let valid = save_path(&self.documents, &request.name, request.extension.as_deref()).is_ok();
            let (closed, action) = ui_kit::Window::new(egui::Id::unique("ipad_save_name"), "file.save", tr!("ipad.files.name_title"))
                .actions(tr!("ipad.files.continue"), tr!("ui.cancel"), None)
                .fields()
                .show(&self.ctx, valid, |ui| {
                    ui.label(tr!("ipad.files.name_help"));
                    ui_kit::text_row(ui, tr!("ipad.files.name"), &mut request.name, "");
                });
            if closed || matches!(action, ui_kit::Action::Ok | ui_kit::Action::Cancel) {
                state.name.take().map(|request| (request, action == ui_kit::Action::Ok))
            } else {
                None
            }
        };
        if let Some((request, accepted)) = answered {
            let path = if accepted {
                match self.prepare_save(&request.name, request.extension.as_deref()) {
                    Ok(path) => Some(path),
                    Err(error) => {
                        self.error(error);
                        None
                    }
                }
            } else {
                None
            };
            let _ = request.answer.send(path);
            self.ctx.request_repaint();
        }
    }
}

/// A lexical prefix is insufficient: an existing ancestor may be a symlink outside the
/// sandbox's private working store. Missing descendants are allowed for exporters' assets.
fn private_path(directory: &Path, path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|part| matches!(part, Component::ParentDir)) {
        return false;
    }
    let Ok(root) = directory.canonicalize() else { return false };
    let mut existing = path;
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return false;
                }
                return existing.canonicalize().is_ok_and(|resolved| resolved.starts_with(&root));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(parent) = existing.parent() else { return false };
                existing = parent;
            }
            Err(_) => return false,
        }
    }
}

fn check_write(directory: &Path, id: &str, params: &serde_json::Value, session: &Session) -> Result<(), String> {
    if id.starts_with("markup.") {
        return Err(tr!("ui.ipad_review_sidecars_unavailable").to_string());
    }
    let check = |path: &str| -> Result<(), String> {
        if private_path(directory, Path::new(path)) {
            Ok(())
        } else {
            Err("Use Save Copy or Export to choose a Files destination; direct writes outside the private iPad working store are not supported"
                .into())
        }
    };
    let field = |key| match params.get(key).and_then(serde_json::Value::as_str) {
        Some(path) => check(path),
        None => Ok(()), // The command's own schema reports missing or malformed parameters.
    };
    if matches!(id, "file.save" | "file.save_all")
        && let Some(path) = params.get("path").and_then(serde_json::Value::as_str).filter(|path| !path.trim().is_empty()).or(session.path.as_deref())
    {
        check(path)?;
    }
    // Export commands share `path`; inspect their other parameters normally (a model's
    // occurrence `path` is an array, and import/source paths remain readable).
    if id.split('.').any(|part| part.starts_with("export"))
        || matches!(
            id,
            "file.save_as" | "file.save_mesh" | "component.extract" | "drawing.template.save" | "drawing.print" | "assembly.bom" | "file.trash"
        )
    {
        field("path")?;
    }
    if matches!(id, "doc.open" | "file.insert_step") && params.get("split_to_files").and_then(serde_json::Value::as_bool) == Some(true) {
        let destination = params
            .get("split_folder")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(Path::new)
            .or_else(|| params.get("path").and_then(serde_json::Value::as_str).and_then(|path| Path::new(path).parent()));
        if let Some(destination) = destination {
            check(&destination.to_string_lossy())?;
        }
    }
    if matches!(id, "file.export" | "file.save_mesh" | "file.export_urdf" | "file.export_urdf_options")
        && params.get("place_meshes").and_then(serde_json::Value::as_bool) == Some(true)
    {
        // Keep companion meshes with the reserved export; absolute/URI prefixes can name a
        // different provider original. URI references remain usable with place_meshes=false.
        let prefix = params.get("mesh_prefix").and_then(serde_json::Value::as_str).unwrap_or("");
        let relative = Path::new(prefix);
        if prefix.contains("://") || relative.is_absolute() || relative.components().any(|part| matches!(part, Component::ParentDir)) {
            return Err("On iPad, place_meshes requires a relative mesh_prefix inside the export folder".into());
        }
        if let Some(parent) = params.get("path").and_then(serde_json::Value::as_str).and_then(|path| Path::new(path).parent()) {
            check(&parent.join(relative).to_string_lossy())?;
        }
    }
    match id {
        "file.copy" => field("destination")?,
        "file.move" => {
            field("path")?;
            field("destination")?;
        }
        "file.stl_to_step" => field("output")?,
        "motion.load_case" | "motion.simulate" => field("output_path")?,
        "inspect.compare_picture" => field("overlay")?,
        "diagnostics.profile" => field("trace")?,
        "file.locks" if params.get("prune_stale").and_then(serde_json::Value::as_bool) == Some(true) => field("folder")?,
        // This command discovers and rewrites other designs, rather than one explicit
        // destination. It must not update a public/provider original behind the picker.
        "assembly.propagate" if params.get("dry_run").and_then(serde_json::Value::as_bool) == Some(false) => {
            return Err("Propagating changes into other design files is not supported on iPad; export updated copies instead".into());
        }
        _ => {}
    }
    Ok(())
}

fn native_import(scene: &str, extensions: &[&str], directory: &Path) -> Result<NativeFuture, String> {
    #[cfg(target_os = "ios")]
    {
        Ok(Box::pin(winit::platform::ios::documents::import(scene, extensions, directory)?))
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (scene, extensions, directory);
        Err("Files import requires iPadOS".into())
    }
}

fn native_transfer(scene: &str, path: &Path, share: bool) -> Result<NativeFuture, String> {
    #[cfg(target_os = "ios")]
    {
        Ok(Box::pin(if share {
            winit::platform::ios::documents::share(scene, path)?
        } else {
            winit::platform::ios::documents::export(scene, &export_paths(path)?)?
        }))
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (scene, path, share);
        Err("Files export and sharing require iPadOS".into())
    }
}

// Only called for the private directory reserved by an interactive Save As/export. Keep
// companion files/folders together (OBJ materials, URDF meshes), never copy unrelated documents.
#[cfg(any(target_os = "ios", test))]
fn export_paths(path: &Path) -> Result<Vec<PathBuf>, String> {
    let directory = path.parent().ok_or("The export has no parent directory")?;
    let mut paths = vec![path.to_path_buf()];
    for entry in std::fs::read_dir(directory).map_err(|error| error.to_string())?.take(513) {
        let entry = entry.map_err(|error| error.to_string())?;
        let other = entry.path();
        if other == path {
            continue;
        }
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if !(kind.is_file() || kind.is_dir()) {
            return Err("The export contains a non-file entry".into());
        }
        paths.push(other);
        if paths.len() > 512 {
            return Err("The export contains too many companion files".into());
        }
    }
    Ok(paths)
}

fn available(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

fn save_path(documents: &Path, name: &str, extension: Option<&str>) -> Result<PathBuf, ()> {
    let name = name.trim();
    if name.is_empty() || name.len() > 240 || name.contains(['/', '\\', '\0', ':']) || name.starts_with('.') {
        return Err(());
    }
    let path = Path::new(name);
    let mut parts = path.components();
    if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
        return Err(());
    }
    let mut path = documents.join(path);
    if path.extension().is_none()
        && let Some(extension) = extension
    {
        if extension.is_empty() || !extension.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(());
        }
        path.set_extension(extension);
    }
    Ok(path)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            // Nextest runs tests in separate processes, whose counters all start at zero.
            // Claim a fresh directory before Drop can take ownership of its contents.
            let pid = std::process::id();
            let sandbox = loop {
                let id = NEXT.fetch_add(1, Ordering::Relaxed);
                let root = std::env::temp_dir().join(format!("solidcraft-private-files-{pid}-{id}"));
                match std::fs::create_dir(&root) {
                    Ok(()) => break Self(root),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("cannot create test directory {}: {error}", root.display()),
                }
            };
            std::fs::create_dir(sandbox.0.join("Documents")).unwrap();
            std::fs::create_dir_all(sandbox.0.join("Library/Application Support/SolidCraft/Documents")).unwrap();
            sandbox
        }

        fn files(&self) -> Files {
            Files::new(self.0.join("Library/Application Support/SolidCraft/Documents"), egui::Context::default())
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn review_markups_are_refused_in_private_documents_and_worker_copies() {
        solidcraft_ui_egui::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let sandbox = Sandbox::new();
        let files = sandbox.files();
        let mut session = solidcraft_engine_app::session();
        files.configure_session(&mut session);
        let path = files.documents.join("review.sc");
        session.execute("file.save_as", &json!({"path":path})).unwrap();
        let commands: Vec<_> = solidcraft_engine_app::command_specs().into_iter().filter(|c| c.id.starts_with("markup.")).collect();
        assert!(!commands.is_empty());
        for command in commands {
            let error = session.scratch().execute(command.id, &json!({})).unwrap_err();
            assert!(error.to_string().contains("companion .markups.json"), "{}: {error}", command.id);
        }
        assert!(!files.documents.join("review.sc.markups.json").exists());
        assert!(!session.is_dirty());
    }

    #[test]
    fn legacy_public_designs_require_an_explicit_private_copy_without_moving_the_original() {
        let sandbox = Sandbox::new();
        let original = sandbox.0.join("Documents/Existing.sc");
        let mut old = Session::default();
        old.doc_mut().name = "Original".into();
        old.execute("file.save_as", &json!({"path":original})).unwrap();
        let files = sandbox.files();
        let mut session = Session::default();
        files.configure_session(&mut session);
        session.execute("doc.open", &json!({"path":original})).unwrap();
        files.guard_session(&mut session);
        assert!(session.read_only);
        assert_eq!(std::fs::read_dir(&files.documents).unwrap().count(), 0, "opening an old path does not silently migrate it");
        session.doc_mut().name = "Edited locally".into();
        assert!(session.is_dirty());

        // Another Files client edits the public original while this document is open.
        old.doc_mut().name = "Changed in Files".into();
        old.execute("file.save", &json!({})).unwrap();
        let externally_changed = std::fs::read(&original).unwrap();
        for overwrite in [false, true] {
            assert!(session.execute("file.save", &json!({"overwrite":overwrite})).is_err());
            assert!(session.scratch().execute("file.save_as", &json!({"path":original,"overwrite":overwrite})).is_err());
        }
        // Cancelling the native export must discard only the scratch result, never adopt it.
        let offered = files.prepare_save("Edited", Some("sc")).unwrap();
        let mut copy = session.scratch();
        copy.execute("file.save_as", &json!({"path":offered})).unwrap();
        drop(copy);
        assert_eq!(session.path.as_deref(), original.to_str());
        assert!(session.read_only && session.is_dirty());
        assert_eq!(std::fs::read(&original).unwrap(), externally_changed);
        assert_eq!(
            std::fs::read_dir(sandbox.0.join("Documents"))
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.path().extension().is_some_and(|x| x == "sc"))
                .count(),
            1
        );

        // A confirmed new private destination supports subsequent ordinary Save.
        session.execute("file.save_as", &json!({"path":offered})).unwrap();
        files.guard_session(&mut session);
        assert!(!session.read_only);
        session.doc_mut().name = "Another edit".into();
        session.execute("file.save", &json!({})).unwrap();
        let mut reopened = Session::default();
        reopened.execute("doc.open", &json!({"path":offered})).unwrap();
        assert_eq!(reopened.doc.name, "Another edit");
        assert_eq!(std::fs::read(&original).unwrap(), externally_changed);
    }

    #[test]
    fn direct_commands_and_worker_copies_cannot_write_into_public_documents() {
        let sandbox = Sandbox::new();
        let files = sandbox.files();
        let public = sandbox.0.join("Documents/Outside.sc");
        let mut session = Session::default();
        files.configure_session(&mut session);
        for (command, key) in [
            ("file.save", "path"),
            ("file.save_as", "path"),
            ("file.export", "path"),
            ("timeline.export_script", "path"),
            ("file.copy", "destination"),
            ("file.move", "destination"),
            ("file.trash", "path"),
            ("file.stl_to_step", "output"),
            ("drawing.template.save", "path"),
            ("drawing.print", "path"),
            ("component.extract", "path"),
            ("assembly.bom", "path"),
            ("inspect.compare_picture", "overlay"),
            ("motion.simulate", "output_path"),
            ("diagnostics.profile", "trace"),
        ] {
            let params = json!({(key):public});
            let error = session.scratch().execute(command, &params).unwrap_err();
            assert!(matches!(error, solidcraft_engine::EngineError::Refused { .. }), "{command}: {error}");
            assert!(!public.exists(), "{command}");
        }
        session.execute("file.new", &json!({})).unwrap();
        assert!(matches!(session.execute("file.save", &json!({"path":public})), Err(solidcraft_engine::EngineError::Refused { .. })));
        // Save All calls the engine's save helper directly. Reading and editing a public
        // original in one command sequence must not bypass the host's write check.
        let mut original = Session::default();
        original.execute("file.save_as", &json!({"path":public})).unwrap();
        let original_bytes = std::fs::read(&public).unwrap();
        session.execute("doc.open", &json!({"path":public})).unwrap();
        session.doc_mut().name = "Public edit".into();
        assert!(session.is_dirty());
        assert!(matches!(session.execute("file.save_all", &json!({})), Err(solidcraft_engine::EngineError::Refused { .. })));
        assert!(session.is_dirty());
        assert_eq!(std::fs::read(&public).unwrap(), original_bytes);
        let private = files.documents.join("Working.sc");
        session.execute("file.save_as", &json!({"path":private})).unwrap();
        session.doc_mut().name = "Private edit".into();
        assert_eq!(session.execute("file.save_all", &json!({})).unwrap()["saved_count"], 1);
        assert!(!session.is_dirty());
        assert_eq!(std::fs::read(&public).unwrap(), original_bytes);
        assert!(check_write(&files.documents, "assembly.propagate", &json!({"dry_run":true}), &session).is_ok());
        assert!(check_write(&files.documents, "assembly.propagate", &json!({"dry_run":false}), &session).is_err());
        for command in ["doc.open", "file.insert_step"] {
            assert!(check_write(&files.documents, command, &json!({"path":public, "split_to_files":true}), &session).is_err());
            assert!(
                check_write(&files.documents, command, &json!({"path":public, "split_to_files":true, "split_folder":files.documents}), &session)
                    .is_ok()
            );
        }
        let urdf = files.documents.join("robot.urdf");
        for prefix in ["/outside/", "../outside/", "file:///outside/", "package://outside/meshes/"] {
            let params = json!({"path":urdf, "place_meshes":true, "mesh_prefix":prefix});
            assert!(matches!(session.scratch().execute("file.export_urdf", &params), Err(solidcraft_engine::EngineError::Refused { .. })));
        }
        assert!(
            check_write(&files.documents, "file.export_urdf", &json!({"path":urdf, "place_meshes":true, "mesh_prefix":"meshes/"}), &session).is_ok()
        );
    }

    #[test]
    fn failed_or_dropped_provider_transfers_remove_only_their_reserved_copy() {
        let sandbox = Sandbox::new();
        let files = sandbox.files();
        let original = sandbox.0.join("Documents/Existing.sc");
        std::fs::write(&original, b"original bytes").unwrap();
        let failed = files.prepare_save("First", Some("sc")).unwrap();
        std::fs::write(&failed, b"complete staged copy").unwrap();
        let answer = files.publish(&failed).unwrap();
        assert!(answer.recv().unwrap().is_err(), "no scene is bound to this test");
        assert!(!Path::new(&failed).parent().unwrap().exists());

        let cancelled = files.prepare_save("Second", Some("sc")).unwrap();
        std::fs::write(&cancelled, b"complete staged copy").unwrap();
        let (answer, _) = mpsc::channel();
        drop(Transfer { future: Box::pin(std::future::pending()), answer, discard_directory: Path::new(&cancelled).parent().map(Path::to_path_buf) });
        assert!(!Path::new(&cancelled).parent().unwrap().exists());
        assert!(files.publish(original.to_str().unwrap()).is_none());
        assert_eq!(std::fs::read(original).unwrap(), b"original bytes");
    }

    #[test]
    #[cfg(unix)]
    fn private_write_paths_reject_parent_traversal_and_symlink_escapes() {
        let sandbox = Sandbox::new();
        let files = sandbox.files();
        let public = sandbox.0.join("Documents");
        std::os::unix::fs::symlink(&public, files.documents.join("alias")).unwrap();
        std::os::unix::fs::symlink(public.join("missing.sc"), files.documents.join("dangling.sc")).unwrap();
        assert!(private_path(&files.documents, &files.documents.join("new/meshes/body.stl")));
        for path in [
            PathBuf::from("relative.sc"),
            files.documents.join("../escape.sc"),
            files.documents.join("alias/new.sc"),
            files.documents.join("dangling.sc"),
        ] {
            assert!(!private_path(&files.documents, &path), "{}", path.display());
        }
        let mut session = Session::default();
        files.configure_session(&mut session);
        assert!(session.execute("file.save_as", &json!({"path": files.documents.join("alias/new.sc")})).is_err());
        assert!(!public.join("new.sc").exists());
    }

    #[test]
    fn save_names_stay_inside_documents() {
        let root = Path::new("/sandbox/Documents");
        for name in ["", "..", "../part", "/tmp/part", "folder/part", "folder\\part", ".hidden", "bad\0name", "bad:name"] {
            assert!(save_path(root, name, Some("sc")).is_err(), "{name:?}");
        }
        assert_eq!(save_path(root, "Bracket", Some("sc")), Ok(root.join("Bracket.sc")));
        assert_eq!(save_path(root, "Bracket.step", Some("step")), Ok(root.join("Bracket.step")));
        assert!(save_path(root, "Bracket", Some("../sc")).is_err());
    }

    #[test]
    fn only_interactive_save_paths_publish_and_each_choice_is_fresh() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("solidcraft-provider-paths-{nonce}"));
        let files = Files::new(root.clone(), egui::Context::default());
        let first = files.prepare_save("Part", Some("sc")).unwrap();
        let second = files.prepare_save("Part", Some("sc")).unwrap();
        assert_ne!(first, second);
        assert!(Path::new(&first).starts_with(&root));
        assert_eq!(Path::new(&first).file_name().unwrap(), "Part.sc");
        assert!(!Path::new(&first).exists(), "picker preparation must not create incomplete design bytes");
        assert!(files.publish("/unrelated/programmatic.sc").is_none());
        assert!(files.prepare_save("../escape", Some("sc")).is_err());
        std::fs::write(&first, b"complete export").unwrap();
        let parent = Path::new(&first).parent().unwrap();
        let assets = parent.join("meshes");
        std::fs::create_dir(&assets).unwrap();
        std::fs::write(assets.join("body.stl"), b"mesh").unwrap();
        let paths = export_paths(Path::new(&first)).unwrap();
        assert_eq!(paths.first().unwrap(), Path::new(&first));
        assert!(paths.contains(&assets), "companion asset directories must travel with the main file");
        assert!(!paths.contains(&PathBuf::from(&second)), "another design is never exported");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn save_as_never_replaces_existing_entries_or_dangling_links() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("solidcraft-ipad-picker-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("Part.sc");
        assert!(available(&path));
        std::fs::write(&path, b"existing design").unwrap();
        assert!(!available(&path));
        assert!(!available(&root));
        let link = root.join("Link.sc");
        std::os::unix::fs::symlink(root.join("missing.sc"), &link).unwrap();
        assert!(!available(&link));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
