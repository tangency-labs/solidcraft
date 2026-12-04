//! The first iPad host keeps documents inside its own sandbox, exposed by Files/Finder.
//! These asynchronous picker sheets never pretend to grant access to external providers.
use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, TryRecvError};
use std::task::Poll;

use solidcraft_ui_egui::{FilePickerFuture, Services, tr, ui_kit};

struct Request {
    name: Option<String>,
    extension: Option<String>,
    files: Vec<PathBuf>,
    answer: mpsc::Sender<Option<String>>,
    error: Option<String>,
}

#[derive(Clone)]
pub struct Files {
    documents: PathBuf,
    request: Rc<RefCell<Option<Request>>>,
    ctx: egui::Context,
}

impl Files {
    pub fn new(documents: PathBuf, ctx: egui::Context) -> Self {
        Self { documents, request: Rc::new(RefCell::new(None)), ctx }
    }

    pub fn services(&self) -> Services {
        let open = self.clone();
        let file = self.clone();
        let save = self.clone();
        Services {
            graphics_backend: Some("metal"),
            pick_open: Some(Box::new(move |extensions| open.pick(None, extensions))),
            pick_file: Some(Box::new(move |_, extensions| file.pick(None, extensions))),
            pick_save: Some(Box::new(move |name, extensions| save.pick(Some(name), extensions))),
            ..Services::default()
        }
    }

    fn pick(&self, name: Option<&str>, extensions: &[&str]) -> FilePickerFuture {
        let (answer, receiver) = mpsc::channel();
        let mut files = Vec::new();
        let mut error = None;
        if name.is_none() {
            match std::fs::read_dir(&self.documents) {
                Ok(entries) => {
                    // A sandbox can contain hostile imports; never follow links or build an
                    // unbounded list on the window thread.
                    for entry in entries.take(512).flatten() {
                        if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                            let path = entry.path();
                            let matches = extensions.is_empty()
                                || path
                                    .extension()
                                    .and_then(|ext| ext.to_str())
                                    .is_some_and(|ext| extensions.iter().any(|e| e.eq_ignore_ascii_case(ext)));
                            if matches {
                                files.push(path);
                            }
                        }
                    }
                    files.sort();
                }
                Err(reason) => error = Some(reason.to_string()),
            }
        }
        if let Ok(mut request) = self.request.try_borrow_mut() {
            // Dropping an earlier sender cancels that request instead of leaving its future pending.
            *request =
                Some(Request { name: name.map(str::to_string), extension: extensions.first().map(|e| (*e).to_string()), files, answer, error });
        }
        self.ctx.request_repaint();
        Box::pin(std::future::poll_fn(move |_| match receiver.try_recv() {
            Ok(value) => Poll::Ready(value),
            Err(TryRecvError::Disconnected) => Poll::Ready(None),
            Err(TryRecvError::Empty) => Poll::Pending,
        }))
    }

    pub fn show(&self) {
        let Ok(mut pending) = self.request.try_borrow_mut() else { return };
        let Some(request) = pending.as_mut() else { return };
        let save = request.name.is_some();
        let mut chosen = None;
        let mut valid = !save;
        if let Some(name) = request.name.as_ref() {
            valid = save_path(&self.documents, name, request.extension.as_deref()).is_ok_and(|path| available(&path));
        }
        let (closed, action) = ui_kit::Window::new(egui::Id::unique("ipad_documents"), "file.open", tr!("ipad.files.title"))
            .actions(if save { tr!("ui.save") } else { "" }, tr!("ui.cancel"), None)
            .fields()
            .show(&self.ctx, valid, |ui| {
                ui.label(tr!("ipad.files.help"));
                if let Some(name) = &mut request.name {
                    ui_kit::text_row(ui, tr!("ipad.files.name"), name, "");
                    if let Ok(path) = save_path(&self.documents, name, request.extension.as_deref()) {
                        if !available(&path) {
                            ui.label(tr!("ipad.files.exists"));
                        }
                    } else {
                        ui.label(tr!("ipad.files.invalid"));
                    }
                } else {
                    if request.files.is_empty() {
                        ui.label(tr!("ipad.files.empty"));
                    }
                    for path in &request.files {
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        if ui_kit::button(ui, name.as_ref(), ui_kit::Button::Normal).clicked() {
                            chosen = Some(path.clone());
                        }
                    }
                }
                if let Some(error) = &request.error {
                    ui.label(error);
                }
            });
        if action == ui_kit::Action::Ok
            && let Some(name) = &request.name
        {
            match save_path(&self.documents, name, request.extension.as_deref()) {
                Ok(path) if available(&path) => chosen = Some(path),
                _ => request.error = Some(tr!("ipad.files.invalid").to_string()),
            }
        }
        if chosen.is_some() || closed || action == ui_kit::Action::Cancel {
            let answer = chosen.map(|path| path.to_string_lossy().into_owned());
            let _ = request.answer.send(answer);
            *pending = None;
            self.ctx.request_repaint();
        }
    }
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
