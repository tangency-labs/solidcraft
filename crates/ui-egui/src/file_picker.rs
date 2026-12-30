//! Native pickers must return to the event loop while the user chooses a file (#1088).
//! The host opens an async sheet; its continuation runs on the UI thread once it answers.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

use serde_json::{Value, json};

use crate::SolveApp;
use crate::ui_kit::{self, Container, Surface};

/// One group of the host's Open dialog: the label it shows for the group, and the extensions it
/// offers (`*` for any file). A group with an empty label is the dialog's own first group, named
/// after its extensions (the type the command reads).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenFilter {
    pub label: String,
    pub extensions: Vec<String>,
}

impl OpenFilter {
    /// The group a command of `extensions` asks for: no label of its own, as its type names it.
    pub(crate) fn unnamed(extensions: &[&str]) -> Self {
        OpenFilter { label: String::new(), extensions: extensions.iter().map(|e| e.to_string()).collect() }
    }

    /// The group `label` asks for: the files a person picks by what they are, not by their type's
    /// extensions.
    pub(crate) fn named(label: &str, extensions: &[&str]) -> Self {
        OpenFilter { label: label.to_string(), extensions: extensions.iter().map(|e| e.to_string()).collect() }
    }

    /// Every extension the groups offer, in order, each once: what a host whose dialog has one list
    /// of types rather than a filter per kind of file offers (the browser).
    pub fn every(filters: &[OpenFilter]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for extension in filters.iter().flat_map(|filter| filter.extensions.iter()) {
            if !out.contains(extension) {
                out.push(extension.clone());
            }
        }
        out
    }
}

/// A host picker answer: a selected path, or `None` when cancelled.
pub type FilePickerFuture = Pin<Box<dyn Future<Output = Option<String>>>>;
/// A host picker answer for several files: the selected paths, none when cancelled.
pub type FilesPickerFuture = Pin<Box<dyn Future<Output = Vec<String>>>>;
type Completion = Box<dyn FnOnce(&mut SolveApp, Option<String>)>;

type Ready = Box<dyn FnOnce(&mut SolveApp)>;

pub(crate) struct Pending {
    future: Pin<Box<dyn Future<Output = Ready>>>,
    /// The dialog of the desktop this waits for; `None`: work of the app's own, which ends by itself.
    dialog: Option<OpenDialog>,
}

/// A dialog of the desktop that has not answered yet.
struct OpenDialog {
    serial: u64,
    /// Since when (ms, [`crate::now_ms`]).
    opened: f64,
    /// Goes on as if the dialog had been cancelled.
    give_up: Ready,
}

/// How long a dialog is open before the window says that it waits for it (ms): one answered soon
/// flashes no notice.
const NOTICE_AFTER_MS: f64 = 5000.0;

/// The dialog the window waits for, by its number, once it has been open for a while. The desktop
/// can lose a dialog (its file chooser crashed or was restarted) and then never answers; until it
/// does no command runs, so the window says what it waits for and offers to go on (#32709).
pub(crate) fn waiting_dialog(app: &SolveApp) -> Option<u64> {
    let dialog = app.file_picker.as_ref()?.dialog.as_ref()?;
    (crate::now_ms() - dialog.opened >= NOTICE_AFTER_MS).then_some(dialog.serial)
}

/// Stop waiting for the dialog of the desktop: what asked for it goes on as if it had been
/// cancelled, and a choice still made there does nothing. `false` when no dialog is open.
pub(crate) fn give_up(app: &mut SolveApp) -> bool {
    let Some(dialog) = app.file_picker.take_if(|pending| pending.dialog.is_some()).and_then(|pending| pending.dialog) else { return false };
    (dialog.give_up)(app);
    true
}

/// The notice over every page that the window waits for a file dialog, with the button to stop
/// waiting. Drawn after the page, which takes no input until the dialog is answered.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(serial) = waiting_dialog(app) else { return };
    let mut stop = false;
    Container::new(ctx, Surface::Toast)
        .area(egui::Id::unique("sc_file_dialog_waits"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -60.0])
        .show(ctx, |ui| {
            let frame = Container::popup_frame(ui.style());
            Container::show_backing(ui, frame, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.strong(tr!(app, "file_dialog.waiting"));
                        ui.label(tr!(app, "file_dialog.hint"));
                    });
                    let button = ui_kit::button(ui, tr!(app, "file_dialog.stop"), ui_kit::Button::Normal);
                    crate::scenario::publish_handle("file_dialog:stop", button.rect.center());
                    stop = button.clicked();
                });
            });
        });
    if stop {
        let _ = crate::operations::cancel(app, &format!("{}{serial}", crate::operations::FILE_DIALOG));
    }
}

struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

/// The panic the Objective-C binding raises when AppKit cannot make a panel.
#[cfg(any(target_os = "macos", test))]
fn panel_unavailable(message: &str) -> bool {
    message.contains("unexpected NULL returned from +[NSSavePanel savePanel]")
        || message.contains("unexpected NULL returned from +[NSOpenPanel openPanel]")
}

// AppKit can return nil when constructing a native panel. The Objective-C
// binding panics in that case; turn just this known failure into a recoverable dialog error.
fn guard_picker<T>(f: impl FnOnce() -> T) -> Result<T, ()> {
    #[cfg(any(target_os = "macos", test))]
    {
        // Caught here and told to the user, so it is no crash to report.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| solidcraft_engine::crash::expected(panel_unavailable, f))) {
            Ok(value) => Ok(value),
            Err(payload) => {
                let message = payload.downcast_ref::<String>().map(String::as_str).or_else(|| payload.downcast_ref::<&str>().copied());
                if message.is_some_and(panel_unavailable) { Err(()) } else { std::panic::resume_unwind(payload) }
            }
        }
    }
    #[cfg(not(any(target_os = "macos", test)))]
    {
        Ok(f())
    }
}

impl SolveApp {
    /// Keep the target design and editors unchanged until the picker answers.
    /// (A save being written keeps it unchanged too, see [`crate::save_job`].)
    pub fn file_picker_busy(&self) -> bool {
        self.file_picker.is_some()
            || self.saving.is_some()
            || self.disk_prompt
            || self.insert_design_options.is_some()
            || (crate::documents::saving_to_close(self) && crate::save_job::host_pending(self, self.session.uid))
    }

    pub(crate) fn pick_open(&mut self, complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        self.pick_open_filters(&[], complete);
    }

    /// Open a file of this type: the picker offers these extensions first (#1801).
    pub(crate) fn pick_open_for(&mut self, extensions: &[&str], complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        let filters: Vec<OpenFilter> = (!extensions.is_empty()).then(|| OpenFilter::unnamed(extensions)).into_iter().collect();
        self.pick_open_filters(&filters, complete);
    }

    /// Open a file, with the picker's groups named: the dialog opens on the first group, and the
    /// host adds the kinds of file every Open offers after them (Insert PCB picks a board by what
    /// it is, not by its files' extensions).
    pub(crate) fn pick_open_filters(&mut self, filters: &[OpenFilter], complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        // A file dropped on the window answers for the dialog (`drop_path`), which never shows.
        if let Some(path) = self.dropped_pick.take() {
            complete(self, Some(path));
            return;
        }
        // The dialog offers the files installed importer plugins read too.
        solidcraft_engine::io::formats::set_plugin_open_filters(solidcraft_engine::plugin::open_filters(&self.session));
        self.begin_picker(|services| services.pick_open.as_ref().map(|pick| pick(filters)), Box::new(complete));
    }

    /// Open one or more files of this type. A host with [`crate::Services::pick_open_many`] shows
    /// a dialog that allows several files. Without one, the ordinary open dialog answers one path.
    pub(crate) fn pick_open_many_for(&mut self, extensions: &[&str], complete: impl FnOnce(&mut SolveApp, Vec<String>) + 'static) {
        let filters: Vec<OpenFilter> = (!extensions.is_empty()).then(|| OpenFilter::unnamed(extensions)).into_iter().collect();
        if self.services.pick_open_many.is_none() {
            self.pick_open_for(extensions, move |app, path| complete(app, path.into_iter().collect()));
            return;
        }
        if self.file_picker_busy() {
            return;
        }
        // A dropped file answers here too, as in [`Self::pick_open_filters`].
        if let Some(path) = self.dropped_pick.take() {
            complete(self, vec![path]);
            return;
        }
        solidcraft_engine::io::formats::set_plugin_open_filters(solidcraft_engine::plugin::open_filters(&self.session));
        let future = guard_picker(|| self.services.pick_open_many.as_ref().map(|pick| pick(&filters)));
        match future {
            Ok(Some(future)) => self.begin_guarded_picker(Ok(future), complete),
            Ok(None) => complete(self, Vec::new()),
            Err(()) => self.begin_guarded_picker::<Vec<String>>(Err(()), complete),
        }
    }

    /// Ask for one file of a kind (`label`, `extensions`), with the host's dialog for it, or the
    /// Open dialog where the host has none. (The agent chat asks for its files; the web build has
    /// no chat.)
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn pick_file(&mut self, label: &str, extensions: &[&str], complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        self.begin_picker(
            |services| match services.pick_file.as_ref() {
                Some(pick) => Some(pick(label, extensions)),
                None => services.pick_open.as_ref().map(|pick| pick(&[OpenFilter::named(label, extensions)])),
            },
            Box::new(complete),
        );
    }

    pub(crate) fn pick_save(&mut self, name: &str, extensions: &[&str], complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        // Read now, not at the start of the frame: a tab's menu switches designs, then saves.
        *self.services.save_dialog_own.borrow_mut() = self.session.path.iter().chain(self.session.drawing_files.values()).cloned().collect();
        let name = offered_file_name(name, cfg!(windows));
        self.begin_picker(|services| services.pick_save.as_ref().map(|pick| pick(&name, extensions)), Box::new(complete));
    }

    /// Ask for a program (a slicer). Without a host dialog, the answer is a cancel.
    pub(crate) fn pick_program(&mut self, title: &str, complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        self.begin_picker(|services| services.pick_program.as_ref().map(|pick| pick(title)), Box::new(complete));
    }

    /// Ask for files, several at once (the agent chat's files): the types `extensions` names listed
    /// under `label`, or any type when it names none. The host's dialog for several, else one file
    /// as [`Self::pick_file`] asks.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn pick_files(&mut self, label: &str, extensions: &[&str], complete: impl FnOnce(&mut SolveApp, Vec<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        match self.services.pick_files.as_ref() {
            Some(pick) => {
                let future = guard_picker(|| pick(label, extensions));
                self.begin_guarded_picker(future, complete);
            }
            None => self.pick_file(label, extensions, move |app, path| complete(app, path.into_iter().collect())),
        }
    }

    /// Ask for folders, several at once (the agent chat's files): the host's dialog for several,
    /// else one as [`Self::pick_folder`] asks.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn pick_folders(&mut self, complete: impl FnOnce(&mut SolveApp, Vec<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        match self.services.pick_folders.as_ref() {
            Some(pick) => {
                let future = guard_picker(pick);
                self.begin_guarded_picker(future, complete);
            }
            None => self.pick_folder("", move |app, path| complete(app, path.into_iter().collect())),
        }
    }

    /// Ask for files and folders in one dialog, several at once, where the host's dialog can
    /// (macOS). Without one, the answer is a cancel (the chat then offers files and folders apart).
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn pick_files_or_folders(&mut self, complete: impl FnOnce(&mut SolveApp, Vec<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        match self.services.pick_files_or_folders.as_ref() {
            Some(pick) => {
                let future = guard_picker(pick);
                self.begin_guarded_picker(future, complete);
            }
            None => complete(self, Vec::new()),
        }
    }

    /// Ask for a folder, starting in `current` (empty: the folder last used): a plugin field's
    /// Browse button, the document library's folder, a folder setting, or one the agent chat
    /// attaches. The plugin dialog shows Browse only when this service is set. Without a host
    /// dialog, the answer is a cancel and nothing is changed.
    pub(crate) fn pick_folder(&mut self, current: &str, complete: impl FnOnce(&mut SolveApp, Option<String>) + 'static) {
        if self.file_picker_busy() {
            return;
        }
        self.begin_picker(|services| services.pick_folder.as_ref().map(|pick| pick(current)), Box::new(complete));
    }

    fn begin_picker(&mut self, open: impl FnOnce(&crate::Services) -> Option<FilePickerFuture>, complete: Completion) {
        match guard_picker(|| open(&self.services)) {
            Ok(Some(future)) => self.begin_guarded_picker(Ok(future), complete),
            Ok(None) => complete(self, None),
            Err(()) => self.begin_guarded_picker::<Option<String>>(Err(()), complete),
        }
    }

    // Panel creation can happen either in the service call or on the first poll.
    // All single and batch pickers must cross both boundaries.
    fn begin_guarded_picker<T: Default + 'static>(
        &mut self,
        future: Result<Pin<Box<dyn Future<Output = T>>>, ()>,
        complete: impl FnOnce(&mut SolveApp, T) + 'static,
    ) {
        let mut future = match future {
            Ok(future) => future,
            Err(()) => {
                self.picker_unavailable();
                complete(self, T::default());
                return;
            }
        };
        let future = std::future::poll_fn(move |cx| match guard_picker(|| future.as_mut().poll(cx)) {
            Ok(Poll::Pending) => Poll::Pending,
            Ok(Poll::Ready(path)) => Poll::Ready(Ok(path)),
            Err(()) => Poll::Ready(Err(())),
        });
        // Called once: with the dialog's answer, or when the wait for it is given up.
        let complete = Rc::new(RefCell::new(Some(complete)));
        let unanswered = complete.clone();
        self.begin_file_task(future, move |app, result| {
            let Some(complete) = complete.take() else { return };
            match result {
                Ok(path) => complete(app, path),
                Err(()) => {
                    app.picker_unavailable();
                    complete(app, T::default());
                }
            }
        });
        if let Some(pending) = self.file_picker.as_mut() {
            let give_up: Ready = Box::new(move |app| {
                if let Some(complete) = unanswered.take() {
                    complete(app, T::default());
                }
            });
            pending.dialog = Some(OpenDialog { serial: crate::operations::serial(), opened: crate::now_ms(), give_up });
        }
    }

    fn picker_unavailable(&mut self) {
        // The copies have each part where a release still computing puts it.
        crate::joint_drag::land(self);
        let unlanded = crate::save_job::land_behind(self);
        crate::save_job::say_unlanded(self, unlanded);
        let mut message = tr!(self, "file.picker_unavailable").to_string();
        if self.session.is_dirty() {
            if let Some(autosave) = self.autosave.as_mut() {
                let dir = autosave.dir.display().to_string();
                let result = autosave.save(&self.session);
                message = match result {
                    Ok(_) => format!("{message} {}", tr!(self, "file.picker_recovery_saved", path = &dir)),
                    Err(error) => format!("{message} {} {error}", tr!(self, "file.picker_recovery_failed")),
                };
            } else {
                message = format!("{message} {}", tr!(self, "file.picker_recovery_failed"));
            }
        }
        // Which unsaved designs Save writes with no dialog, and which only a dialog can.
        let (mut savable, mut unsavable, mut not_kept) = (false, false, None);
        let mut autosave = self.autosave.as_mut();
        for session in self.docs.background().chain([&self.session]).filter(|s| s.is_dirty()) {
            if crate::recovery_ui::has_own_file(session) {
                savable = true;
                continue;
            }
            unsavable = true;
            match autosave.as_mut().map(|a| a.keep_copy(session)) {
                Some(Ok(())) => {}
                Some(Err(error)) => not_kept = Some(error.to_string()),
                None => not_kept = Some(String::new()),
            }
        }
        if savable {
            message = format!("{message} {}", tr!(self, "file.picker_save_first"));
        }
        // Quitting is advised only when nothing would be lost by it.
        message = match not_kept {
            Some(error) => format!("{message} {} {error}", tr!(self, "file.picker_keep_open")),
            None => {
                if unsavable {
                    message = format!("{message} {}", tr!(self, "file.picker_kept_copy"));
                }
                format!("{message} {}", tr!(self, "file.picker_restart"))
            }
        };
        self.set_status_sticky(message);
    }

    /// Keep the existing picker/input lock while asynchronous file work runs.
    pub(crate) fn begin_file_task<T: 'static>(
        &mut self,
        future: impl Future<Output = T> + 'static,
        complete: impl FnOnce(&mut SolveApp, T) + 'static,
    ) {
        self.file_picker = Some(Pending {
            future: Box::pin(async move {
                let result = future.await;
                Box::new(move |app: &mut SolveApp| complete(app, result)) as Ready
            }),
            dialog: None,
        });
    }

    pub(crate) fn pick_open_command(&mut self, command: &str, params: Value, extensions: &[&str]) {
        let command = command.to_string();
        self.pick_open_for(extensions, move |app, path| {
            if let Some(path) = path {
                let mut params = params;
                params["path"] = json!(path);
                let result = app.run(&command, params);
                if command == "parameters.import"
                    && let Some(dialog) = app.params.as_mut()
                {
                    dialog.error = result.err();
                }
            }
        });
    }

    pub(crate) fn pick_save_command(&mut self, name: &str, extensions: &[&str], command: &str, params: Value) {
        let command = command.to_string();
        self.pick_save(name, extensions, move |app, path| {
            if let Some(path) = path {
                let mut params = params;
                params["path"] = json!(path);
                let result = app.run(&command, params);
                if command == "parameters.export" {
                    // An export that wrote no parameter says why, as a hint since nothing failed:
                    // the design's parameters are all dimensions, which export does not write
                    // (#28815).
                    let (error, notice) = match result {
                        Ok(reply) => (
                            None,
                            reply.get("note").and_then(Value::as_str).map(|_| {
                                let n = reply["not_exported"].as_u64().unwrap_or(0);
                                if n == 1 {
                                    tr!(app, "parameters.export.only_dimensions_one").to_string()
                                } else {
                                    tr!(app, "parameters.export.only_dimensions_many", count = &n.to_string())
                                }
                            }),
                        ),
                        Err(e) => (Some(e), None),
                    };
                    if let Some(dialog) = app.params.as_mut() {
                        dialog.error = error;
                        dialog.notice = notice;
                    }
                }
            }
        });
    }
}

pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(pending) = app.file_picker.as_mut() else { return };
    let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
    let Poll::Ready(complete) = pending.future.as_mut().poll(&mut Context::from_waker(&waker)) else {
        // A fallback for native backends that do not wake reliably. Resizing still draws
        // the ordinary UI in every frame.
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        return;
    };
    if app.file_picker.take().is_some() {
        // The dialog may have kept a button or modifier release for itself (#16460).
        crate::window_chrome::mark_input_stale(ctx);
        complete(app);
        // Hosts can flush writes or restore native input on the following frame.
        ctx.request_repaint();
    }
}

/// `name` as a save dialog is offered it. A design, body or drawing name may hold a `/`
/// (`1/4 inch`), which no file name can. `windows`: the characters Windows refuses go too; elsewhere
/// an open file's own name may hold them (on the web too, in browser storage), and it is offered as it is.
pub(crate) fn offered_file_name(name: &str, windows: bool) -> String {
    let refused = |c: char| c == '/' || c.is_control() || (windows && matches!(c, '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    name.chars().map(|c| if refused(c) { '_' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_dialog_is_offered_a_name_a_file_can_have() {
        assert_eq!(offered_file_name("1/4 inch.sc", false), "1_4 inch.sc");
        assert_eq!(offered_file_name("Rev:2 *.sc", false), "Rev:2 *.sc", "names a file can have are kept");
        assert_eq!(offered_file_name("Rev:2 *.sc", true), "Rev_2 _.sc");
        assert_eq!(offered_file_name("Étagère v1.5.sc", true), "Étagère v1.5.sc");

        let mut h = crate::scenario::Harness::new();
        let offered = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let seen = offered.clone();
        h.app.services.pick_save = Some(Box::new(move |name, _| {
            *seen.borrow_mut() = name.to_string();
            Box::pin(std::future::ready(None))
        }));
        h.app.session.doc_mut().name = "1/4 inch bracket".into();
        crate::toolbar::save_as(&mut h.app);
        h.frames(2);
        assert_eq!(*offered.borrow(), "1_4 inch bracket.sc");
    }
    use solidcraft_engine::geom::prelude::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct Answer {
        path: RefCell<Option<Option<String>>>,
        polls: Cell<usize>,
        waker: RefCell<Option<Waker>>,
    }

    struct Delayed(Rc<Answer>);
    impl Future for Delayed {
        type Output = Option<String>;
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
            self.0.polls.set(self.0.polls.get() + 1);
            *self.0.waker.borrow_mut() = Some(cx.waker().clone());
            self.0.path.borrow_mut().take().map_or(Poll::Pending, Poll::Ready)
        }
    }

    fn picker(app: &mut SolveApp, save: bool) -> Rc<Answer> {
        let answer = Rc::new(Answer::default());
        let captured = answer.clone();
        if save {
            app.services.pick_save = Some(Box::new(move |_, _| Box::pin(Delayed(captured.clone()))));
        } else {
            app.services.pick_open = Some(Box::new(move |_| Box::pin(Delayed(captured.clone()))));
        }
        answer
    }

    fn finish(app: &mut SolveApp, answer: &Answer, path: Option<String>) {
        *answer.path.borrow_mut() = Some(path);
        if let Some(waker) = answer.waker.borrow_mut().take() {
            waker.wake();
        }
        tick(app, &crate::fonts::test_context());
        // A save the answer started is written on a worker: wait for it.
        crate::save_job::tick(app, true);
        assert!(!app.file_picker_busy());
    }

    /// #1088: Open and Save stay pending through real UI frames at changing window sizes.
    /// Model input and tab changes wait, while the event loop keeps painting.
    #[test]
    fn pending_open_and_save_allow_resize_frames_without_changing_the_design() {
        for save in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let before = h.app.session.doc.to_json();
            let answer = picker(&mut h.app, save);
            let completed = Rc::new(Cell::new(0));
            let count = completed.clone();
            let callback = move |_: &mut SolveApp, path: Option<String>| {
                assert!(path.is_none());
                count.set(count.get() + 1);
            };
            if save {
                h.app.pick_save("part.solidcraft", &["solidcraft"], callback);
            } else {
                h.app.pick_open(callback);
            }
            assert_eq!(answer.polls.get(), 0, "the UI action returns before polling");
            for (width, height) in [(1200, 800), (1600, 1000), (960, 600), (1400, 900)] {
                h.call("ui.resize", json!({"width":width,"height":height}));
                h.frames(2);
                assert!(h.app.file_picker_busy());
                assert_eq!(completed.get(), 0);
                assert_eq!(h.ctx.content_rect().width(), width as f32);
            }
            assert!(answer.polls.get() >= 8);
            crate::documents::new_design(&mut h.app);
            crate::documents::close(&mut h.app, 0, true);
            crate::documents::request_quit(&mut h.app);
            h.app.start("solid.box");
            assert!(h.app.run("solid.box", json!({})).is_err());
            h.step(&json!({"key":"N", "cmd":true})).unwrap();
            assert_eq!(h.app.docs.count(), 1);
            assert!(!h.app.quit_requested);
            assert_eq!(h.app.session.doc.to_json(), before);
            // Duplicate requests cannot replace the pending operation.
            h.app.pick_open(|_, _| panic!("duplicate picker"));
            finish(&mut h.app, &answer, None);
            tick(&mut h.app, &h.ctx);
            assert_eq!(completed.get(), 1);
            assert_eq!(h.app.session.doc.to_json(), before);
        }
    }

    #[test]
    fn unavailable_native_panels_write_recovery_before_completion() {
        // Nine host services, with both eager and lazy AppKit construction.
        for kind in 0..9 {
            for during_poll in [false, true] {
                let mut h = crate::scenario::Harness::new();
                h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
                let before = h.app.session.doc.to_json();
                let dir = h.dir.join("panel-recovery");
                crate::recovery_ui::start(&mut h.app, &dir, std::time::Duration::ZERO);
                let fail = move || {
                    if !during_poll {
                        panic!("unexpected NULL returned from +[NSOpenPanel openPanel]");
                    }
                };
                let single = move || -> FilePickerFuture {
                    fail();
                    Box::pin(async { panic!("unexpected NULL returned from +[NSSavePanel savePanel]") })
                };
                let batch = move || -> FilesPickerFuture {
                    fail();
                    Box::pin(async { panic!("unexpected NULL returned from +[NSOpenPanel openPanel]") })
                };
                let completed = Rc::new(Cell::new(false));
                let done = completed.clone();
                let check = move |app: &mut SolveApp| {
                    // Recovery must already be durable when cancellation is delivered.
                    let autosave = app.autosave.as_ref().unwrap();
                    let saver = autosave.active.as_ref().unwrap();
                    let (doc, _) = solidcraft_engine::recovery::load(&autosave.dir, &saver.id).unwrap();
                    assert_eq!(doc.to_json(), app.session.doc.to_json());
                    assert!(app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains(&autosave.dir.display().to_string())));
                    done.set(true);
                };
                let one = move |app: &mut SolveApp, path: Option<String>| {
                    assert!(path.is_none());
                    check(app);
                };
                let done = completed.clone();
                let many = move |app: &mut SolveApp, paths: Vec<String>| {
                    assert!(paths.is_empty());
                    let autosave = app.autosave.as_ref().unwrap();
                    let saver = autosave.active.as_ref().unwrap();
                    let (doc, _) = solidcraft_engine::recovery::load(&autosave.dir, &saver.id).unwrap();
                    assert_eq!(doc.to_json(), app.session.doc.to_json());
                    assert!(app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains(&autosave.dir.display().to_string())));
                    done.set(true);
                };
                match kind {
                    0 => {
                        h.app.services.pick_save = Some(Box::new(move |_, _| single()));
                        h.app.pick_save("part.sc", &["sc"], one);
                    }
                    1 => {
                        h.app.services.pick_open = Some(Box::new(move |_| single()));
                        h.app.pick_open(one);
                    }
                    2 => {
                        h.app.services.pick_file = Some(Box::new(move |_, _| single()));
                        h.app.pick_file("Files", &[], one);
                    }
                    3 => {
                        h.app.services.pick_folder = Some(Box::new(move |_| single()));
                        h.app.pick_folder("", one);
                    }
                    4 => {
                        h.app.services.pick_program = Some(Box::new(move |_| single()));
                        h.app.pick_program("Program", one);
                    }
                    5 => {
                        h.app.services.pick_open_many = Some(Box::new(move |_| batch()));
                        h.app.pick_open_many_for(&[], many);
                    }
                    6 => {
                        h.app.services.pick_files = Some(Box::new(move |_, _| batch()));
                        h.app.pick_files("Files", &[], many);
                    }
                    7 => {
                        h.app.services.pick_folders = Some(Box::new(batch));
                        h.app.pick_folders(many);
                    }
                    _ => {
                        h.app.services.pick_files_or_folders = Some(Box::new(batch));
                        h.app.pick_files_or_folders(many);
                    }
                }
                tick(&mut h.app, &h.ctx);
                assert!(completed.get());
                assert!(!h.app.file_picker_busy());
                assert!(h.app.session.is_dirty());
                assert_eq!(h.app.session.doc.to_json(), before);
            }
        }
    }

    #[test]
    fn unavailable_native_save_panel_keeps_unsaved_design() {
        for during_poll in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let before = h.app.session.doc.to_json();
            h.app.services.pick_save = Some(Box::new(move |_, _| {
                if during_poll {
                    Box::pin(async { panic!("unexpected NULL returned from +[NSSavePanel savePanel]") })
                } else {
                    panic!("unexpected NULL returned from +[NSSavePanel savePanel]")
                }
            }));
            crate::documents::request_quit(&mut h.app);
            crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
            tick(&mut h.app, &h.ctx);
            assert!(!h.app.file_picker_busy());
            assert!(!h.app.quit_requested && h.app.session.is_dirty());
            assert_eq!(h.app.session.doc.to_json(), before);
            assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        }
    }

    /// #37497: a dialog that cannot be made fails again on every retry. The message says to quit
    /// and reopen, and a design with no file is still there afterwards, even after Don't Save,
    /// with the changes made since. Once saved, it is not offered again.
    #[test]
    fn a_failed_save_panel_keeps_a_never_saved_design_through_quit() {
        use crate::documents::{Answer, answer_prompt, close, request_quit};
        #[derive(Clone, Copy, Debug)]
        enum Then {
            // The dialog works after all.
            Save,
            SaveWhileClosing,
            EditAndCloseUnsaved,
            EditAndQuitUnsaved,
        }
        for then in [Then::Save, Then::SaveWhileClosing, Then::EditAndCloseUnsaved, Then::EditAndQuitUnsaved] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let mut latest = h.app.session.doc.to_json();
            let dir = h.dir.join("panel-kept");
            crate::recovery_ui::start(&mut h.app, &dir, std::time::Duration::ZERO);
            h.app.services.pick_save = Some(Box::new(|_, _| panic!("unexpected NULL returned from +[NSSavePanel savePanel]")));
            // Two tries make one copy.
            for _ in 0..2 {
                crate::toolbar::save(&mut h.app);
                tick(&mut h.app, &h.ctx);
            }
            let shown = h.app.status.as_ref().map(|(_, at, _)| *at);
            assert!(shown.is_some() && h.app.status_sticky_at == shown, "it stays until it is closed");
            let status = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
            assert!(status.contains("choose Don't Save") && status.contains("Quit and reopen SolidCraft"), "{status}");
            assert!(!status.contains("File > Save"), "a never-saved design has no file to save to: {status}");
            let path = h.dir.join("Kept.sc").to_string_lossy().into_owned();
            if matches!(then, Then::EditAndCloseUnsaved | Then::EditAndQuitUnsaved) {
                h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
                assert_ne!(h.app.session.doc.to_json(), latest);
                latest = h.app.session.doc.to_json();
            }
            match then {
                Then::Save => {
                    h.app.run("file.save", json!({"path": path})).unwrap();
                }
                Then::SaveWhileClosing => {
                    let chosen = path.clone();
                    h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
                    close(&mut h.app, 0, false);
                    answer_prompt(&mut h.app, Answer::Save);
                    tick(&mut h.app, &h.ctx);
                    crate::save_job::tick(&mut h.app, true);
                    assert!(h.app.session.path.is_none() && !h.app.session.is_dirty(), "the saved tab closed");
                    assert!(std::path::Path::new(&path).is_file());
                }
                Then::EditAndCloseUnsaved => {
                    close(&mut h.app, 0, false);
                    answer_prompt(&mut h.app, Answer::DontSave);
                    assert!(!h.app.session.is_dirty(), "the tab closed");
                }
                Then::EditAndQuitUnsaved => {
                    request_quit(&mut h.app);
                    answer_prompt(&mut h.app, Answer::DontSave);
                    assert!(h.app.quit_requested);
                }
            }
            assert!(crate::recovery_ui::close(&mut h.app).is_empty());
            let left = solidcraft_engine::recovery::orphans(&dir);
            if matches!(then, Then::Save | Then::SaveWhileClosing) {
                assert!(left.is_empty(), "{then:?}: {left:?}");
            } else {
                assert_eq!(left.len(), 1, "{then:?}: {left:?}");
                let (doc, _) = solidcraft_engine::recovery::load(&dir, &left[0].id).unwrap();
                assert_eq!(doc.to_json(), latest, "{then:?}");
            }
        }
    }

    /// #37497: a design that has a file is saved by File > Save, with no dialog.
    #[test]
    fn a_failed_save_panel_says_to_save_a_design_that_has_a_file() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let path = h.dir.join("Filed.sc").to_string_lossy().into_owned();
        h.app.run("file.save", json!({"path": path})).unwrap();
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("unexpected NULL returned from +[NSSavePanel savePanel]")));
        crate::toolbar::save_as(&mut h.app);
        tick(&mut h.app, &h.ctx);
        let status = h.app.status.as_ref().map(|(text, _, _)| text.clone()).unwrap_or_default();
        assert!(status.contains("File > Save") && status.contains("Quit and reopen SolidCraft"), "{status}");
        assert!(!status.contains("Don't Save"), "{status}");
    }

    #[test]
    fn save_as_waits_for_its_path_and_saves_only_on_completion() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let answer = picker(&mut h.app, true);
        let path = h.dir.join("chosen.solidcraft");
        crate::toolbar::save(&mut h.app);
        h.frames(3);
        assert!(h.app.session.is_dirty() && !path.exists());
        finish(&mut h.app, &answer, Some(path.to_string_lossy().into_owned()));
        assert!(path.is_file() && !h.app.session.is_dirty());
        assert_eq!(h.app.session.path.as_deref(), path.to_str());
    }

    /// Export DXF and SVG of a sketch from the window say what the flat file leaves out.
    #[test]
    fn a_sketch_export_shows_what_it_leaves_out() {
        for (command, name) in [("sketch.export_dxf", "mixed.dxf"), ("sketch.export_svg", "mixed.svg")] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("sketch.create3d", json!({})).unwrap();
            h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 5]]})).unwrap();
            h.app.run("sketch.line", json!({"points": [[0, 0], [40, 10]]})).unwrap();
            let sketch = h.app.session.active_sketch.unwrap();
            let answer = picker(&mut h.app, true);
            let path = h.dir.join(name);
            h.app.pick_save_command(name, &[], command, json!({"sketch": sketch}));
            finish(&mut h.app, &answer, Some(path.to_string_lossy().into_owned()));
            assert!(path.is_file(), "{command}");
            assert!(
                h.app.status.as_ref().is_some_and(|(text, _, error)| text.contains("leaves out the sketch's 1 3D curve") && !error),
                "{command}: {:?}",
                h.app.status
            );
        }
    }

    /// #40200: Export STEP or IGES… on a sketch in the browser writes that sketch alone, beside a body
    /// and another sketch, in the format of the name chosen.
    #[test]
    fn a_sketch_exports_alone_from_its_browser_menu() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let mut sketch = |name: &str| {
            h.app.run("sketch.create3d", json!({"name": name})).unwrap();
            h.app.run("sketch.line3d", json!({"points": [[0, 0, 0], [10, 0, 5]]})).unwrap();
            let id = h.app.session.active_sketch.unwrap();
            h.app.run("sketch.finish", json!({})).unwrap();
            id
        };
        let rim = sketch("Rim line");
        sketch("Other line");
        for (name, holds, leaves_out) in [("rim.step", "'Rim line'", "MANIFOLD_SOLID_BREP("), ("rim.igs", "8HRim line", "Other line")] {
            let answer = picker(&mut h.app, true);
            let path = h.dir.join(name);
            crate::toolbar::export_sketch(&mut h.app, rim);
            finish(&mut h.app, &answer, Some(path.to_string_lossy().into_owned()));
            for _ in 0..400 {
                if path.is_file() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                h.frames(1);
            }
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{name}: {e}; {:?}", h.app.status));
            assert!(text.contains(holds) && !text.contains(leaves_out) && !text.contains("Other line"), "{name}: {text}");
        }
    }

    /// The sheet-metal Output buttons must ask where to save, not discard the headless
    /// command's returned text (#6847). Cancelling must not export or change the design.
    #[test]
    fn sheet_exports_wait_for_a_path_and_write_only_on_completion() {
        for (command, extension, field) in [("sheet.export_dxf", "dxf", "dxf"), ("sheet.export_bend_table", "csv", "text")] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            for (id, params) in [
                ("sketch.create", json!({"plane": "XY", "name": "Base"})),
                ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]})),
                ("sketch.finish", json!({})),
                ("sheet.flange", json!({"sketch": "Base"})),
                ("sheet.flange", json!({"edges": [[50, 0, 2.5]], "height": "20 mm", "position": "outside"})),
                ("sketch.create", json!({"plane": "XY", "name": "Marks"})),
                ("sketch.text", json!({"text": "AB", "at": [40, 28], "height": 8})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "Marks", "distance": 1, "operation": "cut"})),
            ] {
                h.app.run(id, params).unwrap();
            }
            let answer = picker(&mut h.app, true);
            let before = h.app.session.doc.to_json();
            let expected = h.app.session.execute(command, &json!({})).unwrap();
            assert!(!h.app.file_picker_busy(), "programmatic calls return text without a picker");
            let text = expected[field].as_str().unwrap();
            assert!(text.contains(if extension == "dxf" { "BEND_UP" } else { "Body1" }));
            let path = h.dir.join(format!("flat.{extension}"));
            let custom = if extension == "dxf" {
                assert!(text.contains("ETCH"), "fixture includes a shallow marking");
                h.app.start(command);
                h.frames(2);
                h.step(&json!({"click": {"handle": "dialog:sheet_dxf:markings"}})).unwrap();
                h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
                assert!(!h.app.file_picker_busy());
                assert!(h.app.dialog.is_none());
                Some(h.app.session.execute(command, &json!({"units":"inches", "bend_lines":false, "markings":false})).unwrap())
            } else {
                None
            };
            for outcome in ["cancel", "fail", "save"] {
                h.app.start(command);
                h.frames(2);
                if extension == "dxf" {
                    assert!(!h.app.file_picker_busy(), "DXF options are shown before the save picker");
                    if outcome == "save" {
                        h.step(&json!({"click": {"handle": "dialog:sheet_dxf:units"}})).unwrap();
                        h.step(&json!({"click": {"handle": "dialog:Units:in"}})).unwrap();
                        h.step(&json!({"click": {"handle": "dialog:sheet_dxf:bend_lines"}})).unwrap();
                        h.step(&json!({"click": {"handle": "dialog:sheet_dxf:markings"}})).unwrap();
                    }
                    h.step(&json!({"click": {"handle": "dialog:Export DXF…"}})).unwrap();
                }
                assert!(h.app.file_picker_busy(), "{command} must open the save picker");
                assert!(!path.exists());
                assert_eq!(h.app.session.doc.to_json(), before);
                let chosen = match outcome {
                    "save" => Some(path.clone()),
                    "fail" => Some(h.dir.join("missing").join(format!("flat.{extension}"))),
                    _ => None,
                };
                finish(&mut h.app, &answer, chosen.map(|p| p.to_string_lossy().into_owned()));
                assert_eq!(path.exists(), outcome == "save");
                if outcome == "fail" {
                    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
                }
                assert_eq!(h.app.session.doc.to_json(), before);
            }
            assert_eq!(std::fs::read_to_string(&path).unwrap(), custom.as_ref().map_or(text, |v| v[field].as_str().unwrap()));
            assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| text.starts_with("Exported ") && !error));
        }
    }

    /// Saving the design says where it went, as an export does (#8693).
    #[test]
    fn saving_the_design_says_where_it_went() {
        let mut h = crate::scenario::Harness::new();
        let path = h.dir.join("Bracket.sc").to_string_lossy().into_owned();
        h.app.run("file.save", json!({"path": path})).unwrap();
        assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *text == format!("Saved {path}") && !error), "{:?}", h.app.status);
        // A save that fails says so instead.
        let missing = h.dir.join("missing").join("Bracket.sc").to_string_lossy().into_owned();
        assert!(h.app.run("file.save", json!({"path": missing})).is_err());
        assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
    }

    #[test]
    fn sheet_exports_without_a_sheet_report_an_error_without_a_picker() {
        let mut h = crate::scenario::Harness::new();
        let asked = Rc::new(Cell::new(0));
        let count = asked.clone();
        h.app.services.pick_save = Some(Box::new(move |_, _| {
            count.set(count.get() + 1);
            Box::pin(std::future::ready(None))
        }));
        for command in ["sheet.export_dxf", "sheet.export_bend_table"] {
            h.app.start(command);
            assert_eq!(asked.get(), 0);
            assert!(!h.app.file_picker_busy());
            assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        }
    }

    #[test]
    fn close_and_quit_wait_for_save_as_and_cancel_or_failure_keeps_changes() {
        for quit in [false, true] {
            for outcome in ["save", "cancel", "fail"] {
                let mut h = crate::scenario::Harness::new();
                h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
                let before = h.app.session.doc.to_json();
                let answer = picker(&mut h.app, true);
                if quit {
                    crate::documents::request_quit(&mut h.app);
                } else {
                    crate::documents::close(&mut h.app, 0, false);
                }
                crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
                h.frames(3);
                assert!(h.app.file_picker_busy() && !h.app.quit_requested);
                assert_eq!(h.app.docs.closing, Some(0));
                let path = match outcome {
                    "save" => Some(h.dir.join("chosen.solidcraft")),
                    "fail" => Some(h.dir.join("missing/chosen.solidcraft")),
                    _ => None,
                };
                finish(&mut h.app, &answer, path.map(|p| p.to_string_lossy().into_owned()));
                if outcome == "save" {
                    assert_eq!(h.app.quit_requested, quit);
                    assert!(!h.app.session.is_dirty());
                    if !quit {
                        assert!(h.app.home.open && h.app.session.doc.features.is_empty());
                    }
                } else {
                    assert!(!h.app.quit_requested && h.app.session.is_dirty());
                    assert!(h.app.docs.quitting.is_none() && h.app.docs.closing.is_none());
                    assert_eq!(h.app.session.doc.to_json(), before);
                }
            }
        }
    }

    #[test]
    fn quit_saves_each_untitled_tab_after_its_own_dialog_answers() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        crate::documents::new_design(&mut h.app);
        h.app.run("solid.box", json!({"length":20,"width":20,"height":20})).unwrap();
        // One dialog per tab is the preference's behaviour; by default several unsaved designs
        // are asked about once, in one list (#11680).
        h.app.preferences.save_prompt_one_at_a_time = true;
        crate::documents::request_quit(&mut h.app);
        for i in 0..2 {
            let answer = picker(&mut h.app, true);
            crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
            h.frames(2);
            assert!(!h.app.quit_requested);
            finish(&mut h.app, &answer, Some(h.dir.join(format!("tab{i}.solidcraft")).to_string_lossy().into_owned()));
            assert_eq!(h.app.quit_requested, i == 1);
        }
        assert!(!crate::documents::any_dirty(&h.app));
    }

    /// #1801: Insert SVG and Insert DXF ask the host for their own file type first; other
    /// opens keep the default list.
    #[test]
    fn sketch_inserts_ask_for_their_file_type() {
        let mut h = crate::scenario::Harness::new();
        let asked: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
        let log = asked.clone();
        h.app.services.pick_open = Some(Box::new(move |filters: &[OpenFilter]| {
            log.borrow_mut().push(filters.first().map(|filter| filter.extensions.clone()).unwrap_or_default());
            Box::pin(std::future::ready(None))
        }));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        for (command, want) in [
            ("sketch.insert_svg", vec!["svg"]),
            ("sketch.insert_dxf", vec!["dxf"]),
            ("file.insert_step", vec![]),
            ("canvas.insert", vec!["png", "jpg", "jpeg", "svg"]),
            ("canvas.decal", vec!["png", "jpg", "jpeg", "svg"]),
        ] {
            h.app.start(command);
            tick(&mut h.app, &h.ctx);
            assert_eq!(asked.borrow().last().cloned(), Some(want.iter().map(|e| e.to_string()).collect::<Vec<_>>()), "{command}");
        }
    }

    #[test]
    fn picker_holds_engine_requests_but_answers_window_resize_requests() {
        let mut h = crate::scenario::Harness::new();
        let answer = picker(&mut h.app, false);
        h.app.pick_open(|_, _| {});
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (command, reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"command":"solid.box","params":{"length":10,"width":10,"height":10}}));
        let (resize, resized) = crate::control::ControlRequest::new("ui.resize", json!({"width":1200,"height":800}));
        let (home, shown) = crate::control::ControlRequest::new("ui.home", json!({"open":true}));
        tx.send(command).unwrap();
        tx.send(resize).unwrap();
        tx.send(home).unwrap();
        h.frames(2);
        assert!(reply.try_recv().is_err());
        assert_eq!(resized.try_recv().unwrap()["ok"], true);
        assert!(shown.try_recv().is_err());
        assert_eq!(h.call("ui.inspect", json!({}))["result"]["file_picker_busy"], true);
        assert!(h.app.session.doc.features.is_empty());
        finish(&mut h.app, &answer, None);
        h.frames(2);
        let result = reply.try_recv().unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(shown.try_recv().unwrap()["ok"], true);
        assert_eq!(h.app.session.doc.features.len(), 1);
    }

    /// #32709: a dialog the desktop lost never answers, and until it does no command runs. The
    /// window says so on every page, and its button lets it go on: what asked for the file sees a
    /// cancel, and the requests held behind the dialog run.
    #[test]
    fn a_file_dialog_that_never_answers_can_be_given_up() {
        for place in ["model", "panel off", "home", "render"] {
            let mut h = crate::scenario::Harness::new();
            match place {
                "panel off" => h.app.preferences.operations_panel = false,
                "home" => h.app.home.open = true,
                "render" => drop(h.call("ui.workspace", json!({"workspace": "render"}))),
                _ => {}
            }
            let answer = picker(&mut h.app, false);
            let answers = Rc::new(RefCell::new(Vec::new()));
            let got = answers.clone();
            h.app.pick_open(move |_, path| got.borrow_mut().push(path));
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.control_rx = Some(rx);
            let (command, reply) = crate::control::ControlRequest::new(
                "engine.execute",
                json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}),
            );
            tx.send(command).unwrap();
            h.frames(3);
            let listed = |h: &crate::scenario::Harness| crate::operations::current(&h.app).into_iter().any(|r| r.label == "File dialog");
            assert!(!listed(&h) && crate::scenario::handle_at("file_dialog:stop").is_none(), "{place}: a dialog just opened has no notice");
            assert!(reply.try_recv().is_err(), "{place}: the command waits");

            h.app.file_picker.as_mut().unwrap().dialog.as_mut().unwrap().opened -= NOTICE_AFTER_MS;
            h.frames(3);
            assert!(listed(&h), "{place}: `ui.operations` lists it");
            crate::test_support::click(&mut h, "file_dialog:stop");
            assert!(!h.app.file_picker_busy(), "{place}: the window waits no more");
            assert_eq!(*answers.borrow(), [None], "{place}: it ended as a cancelled dialog does");
            let said = h.call("ui.messages", json!({})).to_string().contains("no longer waits");
            assert!(said, "{place}: the window says so");
            assert_eq!(reply.try_recv().unwrap()["ok"], true, "{place}: the held command runs");

            *answer.path.borrow_mut() = Some(Some("late.sc".into()));
            h.frames(2);
            assert_eq!(answers.borrow().len(), 1, "{place}: a late choice does nothing");
        }
    }

    /// Work of the app's own that holds the window as a dialog does ends by itself: no row, no X.
    #[test]
    fn file_work_of_the_app_is_no_dialog_to_give_up() {
        let mut h = crate::scenario::Harness::new();
        h.app.begin_file_task(std::future::pending::<()>(), |_, ()| {});
        assert_eq!(waiting_dialog(&h.app), None);
        assert!(!give_up(&mut h.app) && h.app.file_picker_busy());
    }

    /// #32709: an agent asks which tools the plugins offer as it connects (`tools/list`). It only
    /// reads, so it is answered while a file dialog is open.
    #[test]
    fn plugin_tools_are_listed_while_a_file_dialog_is_open() {
        let mut h = crate::scenario::Harness::new();
        let _answer = picker(&mut h.app, false);
        h.app.pick_open(|_, _| {});
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (list, reply) = crate::control::ControlRequest::new("engine.execute", json!({"command": "plugin.tools", "params": {}}));
        tx.send(list).unwrap();
        h.frames(2);
        let reply = reply.try_recv().expect("answered at once");
        assert_eq!(reply["result"]["tools"], json!([]), "{reply}");
        assert!(h.app.file_picker_busy());
    }

    #[test]
    fn canvas_picker_starts_placement_only_after_a_file_is_selected() {
        let mut h = crate::scenario::Harness::new();
        let answer = picker(&mut h.app, false);
        h.app.start("canvas.insert");
        h.frames(2);
        assert!(h.app.tool.is_none());
        finish(&mut h.app, &answer, Some("selected-image.png".into()));
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("canvas.insert"));
        let answer = picker(&mut h.app, false);
        h.app.start("canvas.insert");
        finish(&mut h.app, &answer, None);
        assert!(h.app.tool.is_none(), "cancelling does not resume the old placement");
    }

    /// #3216: pickers for files that aren't designs list the files' own types. On macOS a type
    /// no filter names can't be picked: CSV parameters were greyed out.
    #[test]
    fn parameter_import_and_canvas_images_ask_for_their_file_types() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let asked: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
        let log = asked.clone();
        h.app.services.pick_open = Some(Box::new(move |filters: &[OpenFilter]| {
            log.borrow_mut().push(filters.first().map(|filter| filter.extensions.clone()).unwrap_or_default());
            Box::pin(std::future::ready(None))
        }));
        crate::params_dialog::open(&mut h.app);
        h.frames(2);
        h.step(&json!({"click": {"handle": "params:import"}})).unwrap();
        h.frames(2);
        h.app.params = None;
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.start("canvas.insert");
        h.frames(2);
        assert_eq!(*asked.borrow(), [vec!["csv", "json"], vec!["png", "jpg", "jpeg", "svg"]]);
    }

    /// #4717: a canvas placed with a click on the origin of a sketch on XY, seen from the top,
    /// lies on XY. The origin's XZ square is under the cursor there too, edge-on, and the image
    /// went onto it, out of sight.
    #[test]
    fn a_canvas_clicked_at_the_sketch_origin_lies_where_it_can_be_seen() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        for step in [
            json!({"make_image": "pic.png"}),
            json!({"choose_file": "pic.png"}),
            json!({"call": "ui.view", "params": {"view": "top"}}),
            json!({"start": "canvas.insert"}),
            json!({"click": {"world": [0, 0, 0]}}),
        ] {
            h.step(&step).unwrap();
        }
        let doc = &h.app.session.doc;
        let canvas = doc.canvases.first().expect("the canvas is placed");
        let (vals, _) = doc.param_values();
        let n = doc.canvas_plane(&vals, canvas, &h.app.session.model.state()).unwrap().normal();
        assert!(n.z.abs() > 0.99, "the canvas lies on {n:?}, not on XY");
    }

    /// #13926: a picture dropped on the window starts the Canvas tool with it, as choosing it in
    /// the tool's file dialog does, and a click on the sketch places it. It was opened as a
    /// design instead, and failed ("design file is not UTF-8 JSON").
    /// Dropped on Home, it closes Home so the viewport is there to click.
    #[test]
    fn a_picture_dropped_on_the_window_is_placed_as_a_canvas() {
        #[derive(Debug)]
        struct Dropped(std::path::PathBuf);
        impl egui::DroppedFile for Dropped {
            fn path(&self) -> &std::path::Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                std::fs::read(&self.0).map_err(|e| e.to_string())
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.step(&json!({"make_image": "Plan.PNG"})).unwrap();
        h.step(&json!({"call": "ui.view", "params": {"view": "top"}})).unwrap();
        h.app.home.open = true;
        let tabs = h.app.docs.count();
        let file = h.dir.join("Plan.PNG");
        h.drop_files(egui::pos2(800.0, 500.0), vec![std::sync::Arc::new(Dropped(file)) as egui::DroppedFileHandle]);
        h.frames(2);
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some("canvas.insert"), "{:?}", h.app.status);
        assert_eq!(h.app.docs.count(), tabs, "the drop opened no design");
        assert!(!h.app.home.open, "Home closes so the viewport can be clicked");
        assert!(h.app.session.doc.canvases.is_empty(), "the click places it, not the drop");
        h.step(&json!({"click": {"world": [0, 0, 0]}})).unwrap();
        h.step(&json!({"shot": "dropped-canvas"})).unwrap();
        let doc = &h.app.session.doc;
        assert_eq!(doc.canvases.len(), 1, "{:?}", h.app.status);
        let (vals, _) = doc.param_values();
        let n = doc.canvas_plane(&vals, &doc.canvases[0], &h.app.session.model.state()).unwrap().normal();
        assert!(n.z.abs() > 0.99, "the canvas lies on the sketch's plane, not on {n:?}");
        assert!(h.app.tool.is_none(), "placing it ends the tool");
    }

    /// A canvas and a decal clicked onto a face of a design with many curved faces land on it.
    /// The click sent only the point, and the engine's search of every face of every body for it
    /// gave up ("face capture work limit exceeded"), as on an imported trophy of nine bodies.
    #[test]
    fn a_canvas_and_a_decal_clicked_onto_a_face_of_a_large_design_land_on_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 200, "width": 120, "height": 40, "corner": [20, 20, 0]})).unwrap();
        for i in 0..8 {
            let center = [60 + 45 * (i % 4), 50 + 60 * (i / 4), 60];
            h.app.run("solid.torus", json!({"major": 30, "minor": 8, "center": center, "operation": "new_body"})).unwrap();
        }
        for (index, command) in ["canvas.insert", "canvas.decal"].into_iter().enumerate() {
            for step in [
                json!({"make_image": "pic.png"}),
                json!({"choose_file": "pic.png"}),
                json!({"call": "ui.view", "params": {"view": "iso"}}),
                json!({"start": command}),
                json!({"call": "ui.camera", "params": {"target": [30, 30, 40], "distance": 450}}),
                json!({"click": {"world": [30, 30, 40]}}),
            ] {
                h.step(&step).unwrap();
            }
            assert_eq!(h.app.session.doc.canvases.len(), index + 1, "{command}: the image is placed");
        }
        let doc = &h.app.session.doc;
        let (vals, _) = doc.param_values();
        for canvas in &doc.canvases {
            let plane = doc.canvas_plane(&vals, canvas, &h.app.session.model.state()).unwrap();
            assert!(plane.normal().z.abs() > 0.99 && (plane.origin.z - 40.0).abs() < 1e-6, "{} lies on {plane:?}", canvas.name);
        }
    }

    fn placement_hint_painted(h: &mut crate::scenario::Harness, hint: &str) -> bool {
        fn contains(shape: &egui::Shape, hint: &str) -> bool {
            match shape {
                egui::Shape::Text(text) => text.galley.job.text == hint,
                egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains(shape, hint)),
                _ => false,
            }
        }
        let mut out = h.ctx.run_ui(
            egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))), ..Default::default() },
            |ui| h.app.ui(ui),
        );
        out.textures_delta.clear();
        out.shapes.iter().any(|shape| contains(&shape.shape, hint))
    }

    fn image_placement(command: &str) -> (crate::scenario::Harness, &'static str) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        if command == "canvas.decal" {
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            h.app.fit_view();
        } else {
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        }
        let path = h.dir.join("image.png");
        let png = solidcraft_viewport::png(1, 1, vec![255, 0, 0, 255]).unwrap();
        std::fs::write(&path, png).unwrap();
        let answer = picker(&mut h.app, false);
        h.app.start(command);
        h.frames(2);
        assert!(h.app.tool.is_none());
        finish(&mut h.app, &answer, Some(path.to_string_lossy().into_owned()));
        assert_eq!(h.app.tool.as_ref().map(|tool| tool.cmd), Some(command));
        let hint = if command == "canvas.decal" { "Click a face to place the decal" } else { "Click a plane or face to place the canvas" };
        assert!(placement_hint_painted(&mut h, hint), "{command}: placement instruction is visible");
        // An expired ordinary status must not dismiss the active placement instruction.
        h.app.status = Some(("Old status".into(), h.app.status_now_ms() - 7000.0, false));
        assert!(placement_hint_painted(&mut h, hint));
        (h, hint)
    }

    #[test]
    fn image_placement_hint_clears_after_placement() {
        for command in ["canvas.insert", "canvas.decal"] {
            let (mut h, hint) = image_placement(command);
            let point = if command == "canvas.decal" { json!([5, 5, 10]) } else { json!([4, 3, 0]) };
            h.step(&json!({"click":{"world":point}})).unwrap();
            assert_eq!(h.app.session.doc.canvases.len(), 1, "{command}: {:?}", h.app.status);
            assert!(h.app.tool.is_none());
            assert!(!placement_hint_painted(&mut h, hint));
        }
    }

    #[test]
    fn a_many_picker_returns_every_chosen_file() {
        let mut app = SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.services.pick_open_many = Some(Box::new(|_| Box::pin(std::future::ready(vec!["a.stl".into(), "b.stl".into()]))));
        let got = Rc::new(RefCell::new(Vec::new()));
        let slot = got.clone();
        app.pick_open_many_for(&["stl"], move |_, paths| *slot.borrow_mut() = paths);
        tick(&mut app, &crate::fonts::test_context());
        assert_eq!(got.borrow().as_slice(), ["a.stl", "b.stl"]);
    }

    #[test]
    fn image_placement_hint_clears_on_escape() {
        for command in ["canvas.insert", "canvas.decal"] {
            let (mut h, hint) = image_placement(command);
            h.step(&json!({"key":"Escape"})).unwrap();
            assert!(h.app.tool.is_none());
            assert!(h.app.session.doc.canvases.is_empty());
            assert!(!placement_hint_painted(&mut h, hint));
        }
    }
}
