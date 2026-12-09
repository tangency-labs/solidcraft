//! Android SAF transfers use private working copies. A save is acknowledged only after
//! the system document provider finishes, so cancelling never marks a design saved.
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::task::Poll;

use serde_json::json;
use solidcraft_engine::Session;
use solidcraft_ui_egui::{FilePickerFuture, Services};

use crate::platform::Bridge;

const MAX_RESERVATIONS: usize = 64;
static NEXT: AtomicU64 = AtomicU64::new(1);

enum Answer {
    Open(Sender<Option<String>>),
    Transfer { sender: Sender<Result<(), String>>, reserved: Option<PathBuf> },
}

struct Pending {
    id: u64,
    answer: Answer,
}

#[derive(Default)]
struct State {
    pending: Option<Pending>,
    reserved: BTreeSet<PathBuf>,
    error: Option<String>,
    keyboard: bool,
    password: bool,
    focused: Option<egui::Id>,
}

#[derive(Clone)]
pub struct Files {
    documents: PathBuf,
    bridge: Rc<Bridge>,
    state: Rc<RefCell<State>>,
    ctx: egui::Context,
}

impl Files {
    #[cfg(target_os = "android")]
    pub fn new(app: winit::platform::android::activity::AndroidApp, documents: PathBuf, ctx: egui::Context) -> Result<Self, String> {
        std::fs::create_dir_all(&documents).map_err(|error| error.to_string())?;
        Ok(Self { documents, bridge: Rc::new(Bridge::new(app)?), state: Rc::new(RefCell::new(State::default())), ctx })
    }

    pub fn services(&self) -> Services {
        let open = self.clone();
        let file = self.clone();
        let save = self.clone();
        let finish = self.clone();
        let share = self.clone();
        Services {
            pick_open: Some(Box::new(move |filters| {
                let extensions = solidcraft_ui_egui::OpenFilter::every(filters);
                open.pick_open(&extensions.iter().map(String::as_str).collect::<Vec<_>>())
            })),
            pick_file: Some(Box::new(move |_, extensions| file.pick_open(extensions))),
            pick_save: Some(Box::new(move |name, extensions| save.pick_save(name, extensions))),
            finish_saved_file: Some(Box::new(move |path| finish.publish(path))),
            share_file: Some(Box::new(move |path| share.transfer(path, true, None))),
            // This preview explicitly selects GLES for ANativeWindow ownership;
            // a saved desktop backend preference cannot change that selection.
            graphics_backend: Some("gl"),
            graphics_backend_override: true,
            ..Services::default()
        }
    }

    pub fn configure_session(&self, session: &mut Session) {
        let documents = self.documents.clone();
        let previous = session.command_check();
        session.set_command_check(Some(Arc::new(move |id, params, session| {
            if let Some(check) = &previous {
                check(id, params, session)?;
            }
            check_write(&documents, id, params, session)
        })));
        self.guard_session(session);
    }

    pub fn guard_session(&self, session: &mut Session) {
        // A named path is a private working copy, not a writable connection to its
        // Android document-provider destination. Keep editing and recovery available,
        // but route manual Save through the shared Save Copy picker every time.
        if session.path.is_some() {
            session.read_only = true;
        }
    }

    fn pick_open(&self, extensions: &[&str]) -> FilePickerFuture {
        let (sender, receiver) = mpsc::channel();
        let request = json!({"operation":"open", "directory":self.documents, "extensions":extensions});
        self.begin(request, Answer::Open(sender));
        Box::pin(std::future::poll_fn(move |_| match receiver.try_recv() {
            Ok(path) => Poll::Ready(path),
            Err(mpsc::TryRecvError::Disconnected) => Poll::Ready(None),
            Err(mpsc::TryRecvError::Empty) => Poll::Pending,
        }))
    }

    fn pick_save(&self, name: &str, extensions: &[&str]) -> FilePickerFuture {
        let path = match self.prepare_save(name, extensions.first().copied()) {
            Ok(path) => Some(path.to_string_lossy().into_owned()),
            Err(error) => {
                self.error(error);
                None
            }
        };
        Box::pin(async move { path })
    }

    fn prepare_save(&self, name: &str, extension: Option<&str>) -> Result<PathBuf, String> {
        if self.state.borrow().reserved.len() >= MAX_RESERVATIONS {
            return Err("Too many unfinished exports; finish or cancel the current export first".into());
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|error| error.to_string())?.as_nanos();
        let directory = self.documents.join(format!("Saved-{stamp}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        let path = save_path(&directory, name, extension)?;
        std::fs::create_dir(&directory).map_err(|error| error.to_string())?;
        self.state.borrow_mut().reserved.insert(directory);
        Ok(path)
    }

    fn publish(&self, path: &str) -> Option<Receiver<Result<(), String>>> {
        let directory = Path::new(path).parent()?.to_path_buf();
        if !self.state.borrow_mut().reserved.remove(&directory) {
            return None;
        }
        Some(self.transfer(path, false, Some(directory)))
    }

    fn transfer(&self, path: &str, share: bool, reserved: Option<PathBuf>) -> Receiver<Result<(), String>> {
        let (sender, receiver) = mpsc::channel();
        if !private_path(&self.documents, Path::new(path)) && !(share && share_snapshot(Path::new(path))) {
            let _ = sender.send(Err("Only a private working copy can be exported or shared".into()));
            return receiver;
        }
        self.begin(json!({"operation":if share { "share" } else { "export" },"path":path}), Answer::Transfer { sender, reserved });
        receiver
    }

    fn begin(&self, request: serde_json::Value, answer: Answer) {
        if self.state.borrow().pending.is_some() {
            self.finish(answer, Err("Finish or cancel the open Android document picker first".into()));
            return;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        match self.bridge.request(id, &request) {
            Ok(()) => self.state.borrow_mut().pending = Some(Pending { id, answer }),
            Err(error) => self.finish(answer, Err(error)),
        }
        self.ctx.request_repaint();
    }

    fn finish(&self, answer: Answer, result: Result<Option<String>, String>) {
        match answer {
            Answer::Open(sender) => {
                let path = match result {
                    Ok(path) => path,
                    Err(error) => {
                        self.error(error);
                        None
                    }
                };
                let _ = sender.send(path);
            }
            Answer::Transfer { sender, reserved } => {
                let result = result.and_then(|path| path.map(|_| ()).ok_or_else(|| "Export or sharing cancelled".into()));
                if result.is_err()
                    && let Some(directory) = reserved
                {
                    // This is a fresh reservation made by this Files instance, never an
                    // imported original or an existing working document.
                    let _ = std::fs::remove_dir_all(directory);
                }
                let _ = sender.send(result);
            }
        }
        self.ctx.request_repaint();
    }

    fn error(&self, error: String) {
        self.state.borrow_mut().error = Some(error);
        self.ctx.request_repaint();
    }

    pub fn take_error(&self) -> Option<String> {
        self.state.borrow_mut().error.take()
    }

    /// Physical pixel padding relative to the native root window, in L/T/R/B order.
    /// Combine with content-rect padding by taking each side's maximum, not its sum.
    pub fn system_insets(&self) -> Result<Option<[i32; 4]>, String> {
        self.bridge.system_insets()
    }

    /// Consume eframe's IME output so NativeActivity's dummy input connection never
    /// races our real one. Only the focused Rust TextEdit receives these events.
    pub fn keyboard(&self, ime: Option<egui::output::IMEOutput>) {
        let enabled = ime.is_some();
        let password = ime.is_some_and(|ime| ime.purpose == egui::IMEPurpose::Password);
        let focused = enabled.then(|| self.ctx.memory(|memory| memory.focused())).flatten();
        let mut interrupt = ime.is_some_and(|ime| ime.should_interrupt_composition);
        // Back may hide the Android IME without changing egui focus. A fresh tap
        // on this editor explicitly opens it again and resets the old caret's
        // composition; idle frames must not undo the user's dismissal.
        interrupt |= ime.is_some_and(|ime| {
            self.ctx.input(|input| input.pointer.primary_pressed() && input.pointer.interact_pos().is_some_and(|pos| ime.rect.contains(pos)))
        });
        let changed = {
            let mut state = self.state.borrow_mut();
            let changed = state.keyboard != enabled || state.password != password || state.focused != focused;
            interrupt |= state.focused != focused;
            state.keyboard = enabled;
            state.password = password;
            state.focused = focused;
            changed
        };
        if (changed || interrupt)
            && let Err(error) = self.bridge.keyboard(enabled, password, interrupt)
        {
            self.error(error);
        }
        if enabled {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    pub fn input(&self, raw: &mut egui::RawInput) {
        if !self.state.borrow().keyboard {
            return;
        }
        for _ in 0..128 {
            match self.bridge.poll_text() {
                Ok(Some(value)) => match keyboard_event(&value) {
                    Ok(event) => raw.events.push(event),
                    Err(error) => {
                        self.error(error);
                        break;
                    }
                },
                Ok(None) => break,
                Err(error) => {
                    self.error(error);
                    break;
                }
            }
        }
    }

    pub fn show(&self) {
        if self.state.borrow().pending.is_none() {
            return;
        }
        match self.bridge.poll() {
            Ok(Some(response)) => {
                let id = response.get("id").and_then(serde_json::Value::as_u64);
                let matches = self.state.borrow().pending.as_ref().is_some_and(|pending| Some(pending.id) == id);
                if matches {
                    let pending = self.state.borrow_mut().pending.take();
                    if let Some(pending) = pending {
                        let result = parse_response(&response, &self.documents);
                        self.finish(pending.answer, result);
                    }
                }
            }
            Err(error) => {
                let pending = self.state.borrow_mut().pending.take();
                if let Some(pending) = pending {
                    self.finish(pending.answer, Err(error));
                }
            }
            Ok(None) => {}
        }
        if self.state.borrow().pending.is_some() {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

fn keyboard_event(value: &serde_json::Value) -> Result<egui::Event, String> {
    let text = || -> Result<String, String> {
        let text = value.get("text").and_then(serde_json::Value::as_str).ok_or("Android keyboard text is missing")?;
        if text.len() > 65_536 {
            return Err("Android keyboard text is too long".into());
        }
        Ok(text.to_owned())
    };
    match value.get("kind").and_then(serde_json::Value::as_str) {
        Some("commit") => Ok(egui::Event::Ime(egui::ImeEvent::Commit(text()?))),
        Some("preedit") => Ok(egui::Event::Ime(egui::ImeEvent::Preedit { text: text()?, active_range_chars: None })),
        Some("delete" | "delete_utf16") => {
            let count = |key| -> Result<usize, String> {
                value
                    .get(key)
                    .and_then(serde_json::Value::as_u64)
                    .filter(|count| *count <= 1024)
                    .map(|count| count as usize)
                    .ok_or_else(|| "Invalid Android keyboard deletion".into())
            };
            let before = count("before")?;
            let after = count("after")?;
            Ok(egui::Event::Ime(if value.get("kind").and_then(serde_json::Value::as_str) == Some("delete_utf16") {
                egui::ImeEvent::DeleteSurroundingUtf16 { before_units: before, after_units: after }
            } else {
                egui::ImeEvent::DeleteSurrounding { before_chars: before, after_chars: after }
            }))
        }
        Some("key") => {
            let key = match value.get("key").and_then(serde_json::Value::as_str) {
                Some("Backspace") => egui::Key::Backspace,
                Some("Delete") => egui::Key::Delete,
                Some("Enter") => egui::Key::Enter,
                Some("ArrowLeft") => egui::Key::ArrowLeft,
                Some("ArrowRight") => egui::Key::ArrowRight,
                Some("ArrowUp") => egui::Key::ArrowUp,
                Some("ArrowDown") => egui::Key::ArrowDown,
                Some("Tab") => egui::Key::Tab,
                Some("Escape") => egui::Key::Escape,
                _ => return Err("Unsupported Android input-connection key".into()),
            };
            let flag = |name| value.get(name).and_then(serde_json::Value::as_bool).unwrap_or(false);
            Ok(egui::Event::Key {
                key,
                physical_key: None,
                pressed: flag("pressed"),
                repeat: false,
                modifiers: egui::Modifiers { shift: flag("shift"), alt: flag("alt"), ctrl: flag("ctrl"), command: flag("ctrl"), mac_cmd: false },
            })
        }
        _ => Err("Unsupported Android keyboard event".into()),
    }
}

fn parse_response(response: &serde_json::Value, documents: &Path) -> Result<Option<String>, String> {
    if let Some(error) = response.get("error").and_then(serde_json::Value::as_str) {
        return Err(error.to_owned());
    }
    if response.get("cancelled").and_then(serde_json::Value::as_bool) == Some(true) {
        return Ok(None);
    }
    let path = response.get("path").and_then(serde_json::Value::as_str).ok_or("Android returned no completed file")?;
    if !(private_path(documents, Path::new(path)) || share_snapshot(Path::new(path))) || !Path::new(path).is_file() {
        return Err("Android returned a file outside the private working store".into());
    }
    Ok(Some(path.to_owned()))
}

fn save_path(directory: &Path, name: &str, extension: Option<&str>) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 240 || name.starts_with('.') || name.contains(['/', '\\', ':', '\0']) {
        return Err("The file name is invalid".into());
    }
    let mut path = directory.join(name);
    if path.extension().is_none()
        && let Some(extension) = extension
    {
        if extension.is_empty() || !extension.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err("The file extension is invalid".into());
        }
        path.set_extension(extension);
    }
    Ok(path)
}

fn share_snapshot(path: &Path) -> bool {
    let Some(directory) = path.parent() else { return false };
    if !directory.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.starts_with("solidcraft-share-")) {
        return false;
    }
    let root = std::env::temp_dir();
    let parent_matches = directory.parent().and_then(|parent| parent.canonicalize().ok()) == root.canonicalize().ok();
    parent_matches && private_path(&root, path)
}

fn private_path(directory: &Path, path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|part| matches!(part, Component::ParentDir)) {
        return false;
    }
    let Ok(root) = directory.canonicalize() else { return false };
    let mut ancestor = path;
    loop {
        match std::fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                return !metadata.file_type().is_symlink() && ancestor.canonicalize().is_ok_and(|resolved| resolved.starts_with(&root));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let Some(parent) = ancestor.parent() else { return false };
                ancestor = parent;
            }
            Err(_) => return false,
        }
    }
}

fn check_write(directory: &Path, id: &str, params: &serde_json::Value, session: &Session) -> Result<(), String> {
    // SAF grants the chosen document, not its neighbours. Review notes live in
    // a separate sidecar that this host cannot import or publish with Save Copy.
    // Refuse reads too: an empty list would falsely imply an imported design
    // has no reviews. The session check also covers panel/intent command paths.
    if id.starts_with("markup.") {
        return Err(solidcraft_ui_egui::tr!("ui.android_review_sidecars_unavailable").into());
    }
    let check = |path: &str| {
        if private_path(directory, Path::new(path)) {
            Ok(())
        } else {
            Err("Use Save Copy or Export to choose an Android document destination".to_string())
        }
    };
    let field = |key| params.get(key).and_then(serde_json::Value::as_str).map_or(Ok(()), check);
    if matches!(id, "file.save" | "file.save_all")
        && let Some(path) = params.get("path").and_then(serde_json::Value::as_str).filter(|path| !path.trim().is_empty()).or(session.path.as_deref())
    {
        check(path)?;
    }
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
        let prefix = params.get("mesh_prefix").and_then(serde_json::Value::as_str).unwrap_or("");
        let relative = Path::new(prefix);
        if prefix.contains("://") || relative.is_absolute() || relative.components().any(|part| matches!(part, Component::ParentDir)) {
            return Err("Companion meshes must stay inside the private export folder".into());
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
        "assembly.propagate" if params.get("dry_run").and_then(serde_json::Value::as_bool) == Some(false) => {
            return Err("Export updated copies instead of propagating into other Android document files".into());
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!("solidcraft-android-files-{}-{id}", std::process::id()));
            std::fs::create_dir_all(root.join("Documents")).unwrap();
            Self(root)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn keyboard_preserves_composition_unicode_and_bounded_deletion() {
        assert_eq!(
            keyboard_event(&json!({"kind":"preedit","text":"ü🙂"})).unwrap(),
            egui::Event::Ime(egui::ImeEvent::Preedit { text: "ü🙂".into(), active_range_chars: None })
        );
        assert_eq!(keyboard_event(&json!({"kind":"commit","text":"25.5 mm"})).unwrap(), egui::Event::Ime(egui::ImeEvent::Commit("25.5 mm".into())));
        assert_eq!(
            keyboard_event(&json!({"kind":"delete","before":1,"after":0})).unwrap(),
            egui::Event::Ime(egui::ImeEvent::DeleteSurrounding { before_chars: 1, after_chars: 0 })
        );
        assert_eq!(
            keyboard_event(&json!({"kind":"delete_utf16","before":2,"after":0})).unwrap(),
            egui::Event::Ime(egui::ImeEvent::DeleteSurroundingUtf16 { before_units: 2, after_units: 0 })
        );
        for bad in [json!({"kind":"delete","before":-1,"after":0}), json!({"kind":"delete_utf16","before":1025,"after":0}), json!({"kind":"commit"})]
        {
            assert!(keyboard_event(&bad).is_err());
        }
        let enter = keyboard_event(&json!({"kind":"key","key":"Enter","pressed":true})).unwrap();
        assert!(matches!(enter, egui::Event::Key { key: egui::Key::Enter, pressed: true, .. }));
    }

    #[test]
    fn save_names_cannot_escape_the_reserved_directory() {
        for name in ["", ".", "..", "../part", "a/b", "a\\b", "content:part", "a\0b"] {
            assert!(save_path(Path::new("/private"), name, Some("sc")).is_err(), "{name:?}");
        }
        assert_eq!(save_path(Path::new("/private"), "Part", Some("sc")).unwrap(), Path::new("/private/Part.sc"));
        assert_eq!(save_path(Path::new("/private"), "Part.step", Some("sc")).unwrap(), Path::new("/private/Part.step"));
        assert!(save_path(Path::new("/private"), "Part", Some("../sc")).is_err());
    }

    #[test]
    fn provider_cancellation_and_errors_never_acknowledge_a_save() {
        let sandbox = Sandbox::new();
        let documents = sandbox.0.join("Documents");
        assert!(parse_response(&json!({"cancelled":true}), &documents).unwrap().is_none());
        assert!(parse_response(&json!({"error":"provider disconnected"}), &documents).is_err());
        assert!(parse_response(&json!({"path":"content://provider/document/7"}), &documents).is_err());
        assert!(parse_response(&json!({"path":documents.join("missing.sc")}), &documents).is_err());
        let file = documents.join("Part.sc");
        std::fs::write(&file, b"complete").unwrap();
        assert_eq!(parse_response(&json!({"path":file}), &documents).unwrap(), Some(file.to_string_lossy().into_owned()));
    }

    #[test]
    fn private_paths_reject_parent_traversal_and_external_symlinks() {
        let sandbox = Sandbox::new();
        let documents = sandbox.0.join("Documents");
        assert!(private_path(&documents, &documents.join("future/Part.sc")));
        assert!(!private_path(&documents, &documents.join("../outside.sc")));
        assert!(!private_path(&documents, Path::new("relative.sc")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&sandbox.0, documents.join("outside")).unwrap();
            assert!(!private_path(&documents, &documents.join("outside/Part.sc")));
        }
    }

    #[test]
    fn sharing_accepts_only_the_shared_save_jobs_private_snapshot() {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("solidcraft-share-test-{}-{id}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let snapshot = directory.join("Part.sc");
        std::fs::write(&snapshot, b"complete").unwrap();
        assert!(share_snapshot(&snapshot));
        assert!(!share_snapshot(&directory.join("../elsewhere.sc")));
        let nested = directory.join("solidcraft-share-nested/Part.sc");
        assert!(!share_snapshot(&nested));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn command_guard_protects_external_outputs_and_companion_files() {
        let sandbox = Sandbox::new();
        let documents = sandbox.0.join("Documents");
        let session = Session::default();
        let inside = documents.join("Part.sc");
        let outside = sandbox.0.join("Original.sc");
        for id in ["file.save_as", "file.export", "file.save_mesh", "file.trash"] {
            assert!(check_write(&documents, id, &json!({"path":inside}), &session).is_ok(), "{id}");
            assert!(check_write(&documents, id, &json!({"path":outside}), &session).is_err(), "{id}");
        }
        assert!(
            check_write(&documents, "file.export_urdf", &json!({"path":inside, "place_meshes":true,"mesh_prefix":"../outside"}), &session).is_err()
        );
        assert!(check_write(&documents, "file.export_urdf", &json!({"path":inside, "place_meshes":true,"mesh_prefix":"meshes"}), &session).is_ok());
        assert!(check_write(&documents, "doc.open", &json!({"path":inside, "split_to_files":true,"split_folder":outside}), &session).is_err());
    }

    #[test]
    fn failed_export_discards_only_its_fresh_reservation() {
        let sandbox = Sandbox::new();
        let documents = sandbox.0.join("Documents");
        let files = Files { documents: documents.clone(), bridge: Rc::new(Bridge), state: Rc::default(), ctx: egui::Context::default() };
        let original = documents.join("Original.sc");
        std::fs::write(&original, b"original").unwrap();
        let staged = files.prepare_save("Copy", Some("sc")).unwrap();
        std::fs::write(&staged, b"copy").unwrap();
        let (sender, receiver) = mpsc::channel();
        files.finish(Answer::Transfer { sender, reserved: staged.parent().map(Path::to_path_buf) }, Ok(None));
        assert!(receiver.recv().unwrap().is_err());
        assert!(!staged.exists());
        assert_eq!(std::fs::read(original).unwrap(), b"original");
    }

    #[test]
    fn review_commands_refuse_missing_sidecars_without_losing_embedded_pictures() {
        use solidcraft_ui_egui::scenario::Harness;

        solidcraft_ui_egui::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        let sandbox = Sandbox::new();
        let mut h = Harness::new();
        let files = Files { documents: sandbox.0.join("Documents"), bridge: Rc::new(Bridge), state: Rc::default(), ctx: h.ctx.clone() };
        let original = files.documents.join("Imported.sc");
        // A .sc imported without permission to its neighbouring sidecar can
        // still contain review pictures. The host must retain those bytes.
        // Document keys are basenames; the container writer adds markups/.
        let image = "00000000000000000000000000000001.png";
        let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        h.app.session.doc_mut().markup_images.insert(image.into(), png.clone().into());
        h.app.session.execute("file.save_as", &json!({"path":original})).unwrap();
        let original_bytes = std::fs::read(&original).unwrap();
        let imported = solidcraft_engine::io::read_design(&original_bytes).unwrap();
        assert_eq!(imported.markup_images[image].as_bytes(), png, "the imported fixture contains the embedded picture");
        files.configure_session(&mut h.app.session);

        // The review list calls the session directly; panel writes and intent
        // actions use SolveApp::run. Both must give the same explicit refusal.
        let error = h.app.session.execute("markup.list", &json!({})).unwrap_err();
        assert!(error.to_string().contains(".markups.json"));
        for id in ["markup.add", "markup.edit", "markup.reply", "markup.image", "markup.resolve", "markup.reject", "markup.reopen", "markup.delete"] {
            let error = h.app.run(id, json!({"text":"Review note","at":[0,0,0],"markup":1,"reason":"Done","remove":image})).unwrap_err();
            assert!(error.contains(".markups.json"), "{id}: {error}");
        }
        assert!(!files.documents.join("Imported.sc.markups.json").exists());
        assert_eq!(std::fs::read(&original).unwrap(), original_bytes);
        assert_eq!(h.app.session.doc.markup_images[image].as_bytes(), png);

        // Refusing review commands does not block ordinary design edits or
        // saving a copy, and a copied container retains every embedded picture.
        h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
        assert!(h.app.session.is_dirty());
        let copy = files.prepare_save("Copy", Some("sc")).unwrap();
        h.app.session.execute("file.save_as", &json!({"path":copy})).unwrap();
        let copied = solidcraft_engine::io::read_design(&std::fs::read(copy).unwrap()).unwrap();
        assert_eq!(copied.markup_images[image].as_bytes(), png);
        assert_eq!(std::fs::read(original).unwrap(), original_bytes);
    }

    #[test]
    fn named_working_copies_save_through_the_provider_and_keep_cancelled_edits_recoverable() {
        use solidcraft_ui_egui::{scenario::Harness, toolbar};

        // Exercise both an imported document and the private path adopted after a
        // successful first export. Neither path is the provider's writable original.
        for folder in ["Imported-provider", "Saved-first-export"] {
            let sandbox = Sandbox::new();
            let mut h = Harness::new();
            let files = Files { documents: sandbox.0.join("Documents"), bridge: Rc::new(Bridge), state: Rc::default(), ctx: h.ctx.clone() };
            files.configure_session(&mut h.app.session);
            assert!(!h.app.session.read_only, "an unnamed design still uses normal Save As");
            let directory = files.documents.join(folder);
            std::fs::create_dir(&directory).unwrap();
            let original = directory.join("Part.sc");
            h.app.session.execute("file.save_as", &json!({"path":original})).unwrap();
            files.guard_session(&mut h.app.session);
            let original_bytes = std::fs::read(&original).unwrap();

            // Replace only the Android provider boundary with a controlled completion.
            // The real toolbar, picker, save worker and shared save acknowledgement run.
            let published = Rc::new(RefCell::new(Vec::new()));
            let requests = published.clone();
            h.app.services = files.services();
            h.app.services.finish_saved_file = Some(Box::new(move |path| {
                let (sender, receiver) = mpsc::channel();
                requests.borrow_mut().push((PathBuf::from(path), sender));
                Some(receiver)
            }));
            h.app.run("solid.box", json!({"length":2,"width":3,"height":4})).unwrap();
            assert!(h.app.session.is_dirty(), "protecting the file must not prevent modelling");
            assert!(h.app.session.execute("file.save", &json!({"overwrite":true})).is_err());
            let all = h.app.run("file.save_all", json!({})).unwrap();
            assert_eq!(all["saved_count"], 0);
            assert_eq!(all["skipped"][0]["reason"], "read_only");
            assert_eq!(std::fs::read(&original).unwrap(), original_bytes);

            toolbar::save(&mut h.app);
            for _ in 0..120 {
                h.frame();
                if !published.borrow().is_empty() {
                    break;
                }
                std::thread::yield_now();
            }
            let (first_copy, sender) = published.borrow_mut().pop().unwrap();
            assert_ne!(first_copy, original, "Save must reserve a fresh provider copy");
            assert!(h.app.session.is_dirty(), "writing scratch bytes is not a successful provider save");
            let external = sandbox.0.join("Provider.sc");
            std::fs::copy(&first_copy, &external).unwrap();
            files.finish(
                Answer::Transfer { sender, reserved: first_copy.parent().map(Path::to_path_buf) },
                Ok(Some(first_copy.to_string_lossy().into_owned())),
            );
            h.frame();
            files.guard_session(&mut h.app.session);
            assert_eq!(h.app.session.path.as_deref(), first_copy.to_str());
            assert!(!h.app.session.is_dirty());
            assert!(h.app.session.read_only);

            h.app.session.doc_mut().name = "Later edits".into();
            let exported_bytes = std::fs::read(&external).unwrap();
            let working_bytes = std::fs::read(&first_copy).unwrap();
            toolbar::save(&mut h.app);
            for _ in 0..120 {
                h.frame();
                if !published.borrow().is_empty() {
                    break;
                }
                std::thread::yield_now();
            }
            let (cancelled, sender) = published.borrow_mut().pop().unwrap();
            assert_ne!(cancelled, first_copy, "even a previously exported design must offer another copy");
            files.finish(Answer::Transfer { sender, reserved: cancelled.parent().map(Path::to_path_buf) }, Ok(None));
            h.frame();
            files.guard_session(&mut h.app.session);
            assert!(h.app.session.is_dirty());
            assert_eq!(h.app.session.path.as_deref(), first_copy.to_str());
            assert_eq!(h.app.session.doc.name, "Later edits");
            assert!(!cancelled.exists());
            assert_eq!(std::fs::read(&first_copy).unwrap(), working_bytes);
            assert_eq!(std::fs::read(&external).unwrap(), exported_bytes);
            assert_eq!(std::fs::read(&original).unwrap(), original_bytes);

            let mut recovery = solidcraft_engine::recovery::Autosaver::new(&sandbox.0.join("Recovery"), std::time::Duration::ZERO).unwrap();
            assert!(recovery.save(&h.app.session).unwrap());
            let bytes = std::fs::read(recovery.dir.join(format!("{}.sc", recovery.id))).unwrap();
            let restored = solidcraft_engine::recovery::restore_bytes(&bytes, h.app.session.path.as_deref()).unwrap();
            assert_eq!(restored.doc.name, "Later edits");
            assert!(h.app.session.is_dirty(), "recovery does not acknowledge an external save");
        }
    }
}
