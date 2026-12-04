//! Save and Save As off the window's thread (#3044): writing a large design (and the model a
//! save keeps with it) takes long enough that the window must keep drawing meanwhile. The
//! command runs on a copy of the session on a worker; the design waits for it like it waits for
//! a file picker, and the outcome is taken up as running the command here would have left it.

use serde_json::Value;
use solidcraft_engine::{EngineError, Session};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use crate::SolveApp;

/// A save being written on a worker thread.
pub struct Saving {
    command: &'static str,
    done: Receiver<(Session, solidcraft_engine::Result<Value>)>,
    /// How far the file is written, and its Cancel: until the file is replaced, a cancelled save
    /// leaves the file and its backup as they were, and the design unsaved.
    pub(crate) progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
}

pub type PersistDesign = Box<dyn Fn(String, Vec<u8>) -> Receiver<Result<(), String>>>;
pub type FinishSavedFile = Box<dyn Fn(&str) -> Option<Receiver<Result<(), String>>>>;

struct ShareSnapshot(std::path::PathBuf);

impl Drop for ShareSnapshot {
    fn drop(&mut self) {
        if let Some(directory) = self.0.parent() {
            // This directory is exclusively created by prepare_share_snapshot below.
            let _ = std::fs::remove_dir_all(directory);
        }
    }
}

fn prepare_share_snapshot(session: Session) -> Result<ShareSnapshot, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
    let directory = std::env::temp_dir().join(format!("solidcraft-share-{stamp}-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir(&directory).map_err(|e| e.to_string())?;
    let name: String = session.doc.name.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':')).take(100).collect();
    let name = name.trim().trim_matches('.');
    let snapshot = ShareSnapshot(directory.join(format!("{}.sc", if name.is_empty() { "Design" } else { name })));
    let bytes = session.design_container(solidcraft_engine::io::DesignCompression::Fast, false, false).map_err(|e| e.to_string())?;
    solidcraft_engine::io::write_atomic(&snapshot.0, &bytes, false).map_err(|e| e.to_string())?;
    Ok(snapshot)
}

async fn receive<T>(receiver: Receiver<Result<T, String>>) -> Result<T, String> {
    std::future::poll_fn(move |_| match receiver.try_recv() {
        Ok(result) => std::task::Poll::Ready(result),
        Err(TryRecvError::Empty) => std::task::Poll::Pending,
        Err(TryRecvError::Disconnected) => std::task::Poll::Ready(Err("The file operation stopped".into())),
    })
    .await
}

/// Share a new complete design snapshot, without saving/renaming/cleaning the live design.
pub(crate) fn share_design(app: &mut SolveApp) {
    if app.services.share_file.is_none() || app.file_picker_busy() {
        return;
    }
    if app.session.forms_prototype.is_some() {
        app.set_status(tr!(app, "forms.prototype.finish_before_save").to_owned(), true);
        return;
    }
    if crate::browser::needs_capture(app, crate::browser::SAVE) {
        app.tree.capture_prompt = Some(crate::browser::SHARE.into());
        return;
    }
    let session = app.session.scratch();
    let (send, done) = std::sync::mpsc::channel();
    if let Err(error) = std::thread::Builder::new().name("share design".into()).spawn(move || {
        let _ = send.send(prepare_share_snapshot(session));
    }) {
        app.set_status(error.to_string(), true);
        return;
    }
    app.begin_file_task(receive(done), |app, result| match result {
        Err(error) => app.set_status(error, true),
        Ok(snapshot) => {
            let Some(share) = &app.services.share_file else { return };
            let Some(path) = snapshot.0.to_str() else {
                app.set_status("The share path is not valid Unicode", true);
                return;
            };
            let done = share(path);
            app.begin_file_task(receive(done), move |app, result| {
                drop(snapshot);
                match result {
                    Ok(()) => app.set_status(tr!(app, "ipad.files.shared").to_string(), false),
                    Err(error) => app.set_status(error, true),
                }
            });
        }
    });
}

/// A completed atomic local write still waiting for its user-chosen Files provider.
pub(crate) struct Published {
    command: String,
    done: Receiver<Result<(), String>>,
    value: Value,
    design: Option<Session>,
}

pub(crate) fn publication_pending(app: &SolveApp, path: &str) -> bool {
    app.pending_exports.iter().any(|pending| pending.value.get("path").and_then(Value::as_str) == Some(path))
}

pub(crate) fn publish_command(app: &mut SolveApp, command: &str, result: &Result<Value, String>) -> bool {
    // Design saves defer adoption in tick below. Only the host knows which paths came from an
    // interactive picker: programmatic exports and ordinary local writes return None here.
    if matches!(command, "file.save" | "file.save_as") {
        return false;
    }
    let Some(value) = result.as_ref().ok() else { return false };
    let Some(path) = value.get("path").and_then(Value::as_str) else { return false };
    let Some(done) = app.services.finish_saved_file.as_ref().and_then(|finish| finish(path)) else { return false };
    app.pending_exports.push(Published { command: command.into(), done, value: value.clone(), design: None });
    true
}

fn tick_published(app: &mut SolveApp) {
    let mut index = 0;
    while index < app.pending_exports.len() {
        let result = match app.pending_exports[index].done.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                index += 1;
                continue;
            }
            Err(TryRecvError::Disconnected) => Err("The file provider stopped before completing the export".into()),
        };
        let Published { command, value, design, .. } = app.pending_exports.remove(index);
        let active = design.as_ref().is_some_and(|copy| app.session.uid == copy.uid && app.session.document_id == copy.document_id);
        if result.is_ok()
            && let Some(copy) = &design
        {
            if active {
                let previous = app.session.path.clone();
                app.session.adopt_save(copy);
                crate::control::post_design_saved(app, &copy.document_id, previous);
            } else if let Some(owner) = app.docs.background_slot_mut(copy.uid).filter(|slot| slot.session.document_id == copy.document_id) {
                let previous_path = owner.session.path.clone();
                owner.session.adopt_save(copy);
                let event = crate::control::BackgroundSavedEvent {
                    document_id: copy.document_id.clone(),
                    path: owner.session.path.clone(),
                    previous_path,
                    disk: owner.session.disk.as_ref().map(|d| serde_json::json!({"len": d.len, "modified_ns": d.modified_ns.map(|n| n.to_string())})),
                };
                let recent = copy.path.iter().cloned().collect();
                crate::control::post_background_saved(app, vec![event], recent);
            }
        }
        let result = result.map(|()| value);
        // A provider can finish after its owner disappeared or moved behind another tab.
        // Completion must not remember that unrelated tab's history or finish its tool.
        if active || design.is_none() {
            app.finish_command_now(&command, &result);
        } else if let Err(error) = &result {
            app.set_status(crate::friendly_error(&command, error), true);
        }
        if matches!(command.as_str(), "sheet.export_dxf" | "sheet.export_bend_table") {
            crate::dialogs_sheet::provider_export_finished(app, &result);
        }
        if design.is_none()
            && let Ok(value) = &result
            && let Some(path) = value.get("path").and_then(Value::as_str)
        {
            let name = std::path::Path::new(path).file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
            crate::toolbar::exported(app, &name, value);
        }
        if design.is_some() {
            offer_container(app, &result);
            show_warning(app, &result);
            let outcome = match &result {
                Ok(_) => crate::operations::Outcome::Done,
                Err(error) => crate::operations::Outcome::Failed(crate::friendly_error(&command, error)),
            };
            crate::operations::ended(app, &format!("save:{command}"), outcome);
            if active {
                crate::documents::saved_for_close(app);
            }
        }
        if result
            .as_ref()
            .is_ok_and(|value| ["warnings", "skipped"].iter().all(|key| value.get(key).and_then(Value::as_array).is_none_or(Vec::is_empty)))
        {
            app.set_status(tr!(app, "ipad.files.exported").to_string(), false);
        }
    }
}

pub(crate) struct HostSaving {
    command: &'static str,
    done: Receiver<Result<(), String>>,
    copy: Session,
    original_path: Option<String>,
    original_name: String,
    /// Preparing Save As can rename the scratch design and advance its own revision.
    original_revision: u64,
    value: Value,
    reply: Option<Sender<Value>>,
    check: Option<solidcraft_engine::schema::ParamCheck>,
}

pub(crate) fn host_pending(app: &SolveApp, uid: u64) -> bool {
    app.host_saves.iter().any(|save| save.copy.uid == uid)
}

/// Whether a browser save is about to replace this path.
pub fn host_path_pending(app: &SolveApp, path: &str) -> bool {
    app.host_saves.iter().any(|save| save.copy.path.as_deref() == Some(path) || save.original_path.as_deref() == Some(path))
}

/// The browser's saved-file time cannot supersede this revision's kept copy.
pub fn protects_host_recovery(app: &SolveApp, session: &Session) -> bool {
    app.host_save_left_dirty.contains(&session.uid)
        || app.host_saves.iter().any(|save| {
            save.copy.uid == session.uid
                && (save.original_revision != session.revision || save.copy.visibility != session.visibility || session.forms_prototype.is_some())
        })
}

impl Saving {
    /// The command writing: `file.save` or `file.save_as`.
    pub(crate) fn command(&self) -> &'static str {
        self.command
    }
}

/// Run `file.save` or `file.save_as` with `params`. On the desktop it runs on a worker and is
/// taken up by [`tick`]. A browser host acknowledges its own write through the same tick.
/// Returns true while the save is under way.
pub fn start(app: &mut SolveApp, command: &'static str, mut params: Value) -> bool {
    if !app.pending_exports.is_empty() {
        return false;
    }
    // An assembly reading its links for a part edited in place takes them up when the read is
    // done: a save before then would record a design that is about to change as saved.
    if let Some(name) = crate::edit_in_place::refreshing_assembly(app) {
        app.set_localized_status(tr!("ui.edit_in_place_save_waits", name = &name), true);
        return false;
    }
    // The window's saves keep the bodies' display meshes, so a file browser can show the model
    // in 3D (Quick Look on macOS, #19328). An explicit `preview` wins.
    if let Some(given) = params.as_object_mut() {
        given.entry("preview").or_insert(Value::Bool(true));
    }
    if app.services.persist_design.is_some() {
        return match start_host(app, command, params, None, None) {
            Ok(()) => true,
            Err(e) => {
                finish_result(app, command, &Err(e));
                false
            }
        };
    }
    // A save keeps print faces only when the user keeps them (#11512).
    crate::print_face_ui::sync(&mut app.session, &app.preferences);
    #[cfg(not(target_arch = "wasm32"))]
    if app.saving.is_none() && app.file_picker.is_none() && !app.file_load_holds() {
        let mut copy = app.session.scratch();
        // The copy has no file: the command saves to this session's (and names the design after it).
        copy.path.clone_from(&app.session.path);
        // This is the user's own Save: only this path may sign with the keyring.
        copy.signing_allowed = true;
        let (tx, rx) = std::sync::mpsc::channel();
        let given = params.clone();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        let job = std::thread::Builder::new().name("save".into()).spawn(move || {
            let result = solidcraft_engine::doc::progress::watch(watching, || copy.execute(command, &given));
            let _ = tx.send((copy, result));
        });
        if job.is_ok() {
            app.saving = Some(Saving { command, done: rx, progress });
            return true;
        }
        // No worker could start: check before the synchronous save so it can still offer a copy.
        if command == "file.save" && params.get("overwrite").and_then(Value::as_bool) != Some(true) && app.session.disk_changed() {
            app.disk_prompt = true;
            return false;
        }
    }
    let r = app.run(command, params);
    offer_container(app, &r);
    false
}

/// Run the same save command as native on a snapshot, then ask the host to persist it.
pub(crate) fn start_host(
    app: &mut SolveApp,
    command: &'static str,
    params: Value,
    reply: Option<Sender<Value>>,
    check: Option<solidcraft_engine::schema::ParamCheck>,
) -> Result<(), String> {
    if app.file_picker_busy() || app.file_load_holds() || host_pending(app, app.session.uid) {
        return Err("a file operation is in progress".into());
    }
    let persist = app.services.persist_design.as_ref().ok_or("no host design storage")?;
    crate::print_face_ui::sync(&mut app.session, &app.preferences);
    let original_path = app.session.path.clone();
    let original_name = app.session.doc.name.clone();
    let original_revision = app.session.revision;
    let mut copy = app.session.scratch();
    copy.path.clone_from(&original_path);
    if let Some(level) = check {
        copy.param_check = level;
    }
    let (value, bytes) = copy.prepare_host_save(command, &params).map_err(|e| e.to_string())?;
    let path = copy.path.clone().ok_or("no path for the prepared save")?;
    if host_path_pending(app, &path) {
        return Err("a save to this file is already in progress".into());
    }
    let done = persist(path, bytes);
    app.host_saves.push(HostSaving { command, done, copy, original_path, original_name, original_revision, value, reply, check });
    Ok(())
}

fn tick_host(app: &mut SolveApp) {
    let mut i = 0;
    while i < app.host_saves.len() {
        let result = match app.host_saves[i].done.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => {
                i += 1;
                continue;
            }
            Err(TryRecvError::Disconnected) => Err("the host save stopped".into()),
        };
        let save = app.host_saves.remove(i);
        finish_host(app, save, result);
    }
    if !app.host_save_left_dirty.is_empty() {
        let dirty = |s: &Session, uid| s.uid == uid && s.is_dirty();
        app.host_save_left_dirty.retain(|uid| dirty(&app.session, *uid) || app.docs.background().any(|s| dirty(s, *uid)));
    }
}

fn finish_host(app: &mut SolveApp, save: HostSaving, result: Result<(), String>) {
    let HostSaving { command, copy, original_name, value, reply, check, .. } = save;
    let owns = |session: &Session| session.uid == copy.uid && session.document_id == copy.document_id;
    let active = owns(&app.session);
    let mut dirty = false;
    let result = result.map(|()| {
        let owner =
            if active { Some(&mut app.session) } else { app.docs.background_mut().find(|slot| owns(&slot.session)).map(|slot| &mut slot.session) };
        if let Some(owner) = owner {
            owner.adopt_host_save(&copy, &original_name);
            dirty = owner.is_dirty();
            if dirty {
                app.host_save_left_dirty.insert(owner.uid);
            }
        }
        value
    });
    if active || result.is_err() {
        app.finish_command(command, &result);
        offer_container(app, &result);
    } else if let Some(path) = copy.path.as_deref() {
        app.home.add_recent(path);
        crate::home::remember_session(&mut app.home, &copy);
        let status = tr!(app, "ui.design_saved", path = crate::display_user_path(path));
        app.set_localized_status(status, false);
    }
    if dirty && let Some(path) = copy.path.as_deref() {
        let status = tr!(app, "ui.browser_saved_earlier", path = crate::display_user_path(path));
        app.set_localized_status(status, false);
    }
    show_warning(app, &result);
    if active {
        crate::documents::saved_for_close(app);
    }
    if let Some(reply) = reply {
        let response = match result {
            Ok(value) => {
                let mut response = serde_json::json!({"ok": true, "result": value});
                if let Some(level) = check {
                    response["param_check"] = serde_json::json!(level.name());
                }
                response
            }
            Err(error) => serde_json::json!({"ok": false, "error": error}),
        };
        let _ = reply.send(response);
    }
}

/// A JSON save refused because the design holds binary data (images, plugin files): its toast
/// offers Save as .sc, so that data is saved rather than left out.
fn offer_container<T>(app: &mut SolveApp, r: &Result<T, String>) {
    if r.as_ref().err().is_some_and(|e| e.contains(solidcraft_engine::io::JSON_CANT_CARRY)) && app.status.as_ref().is_some_and(|s| s.2) {
        app.status_save_sc = true;
    }
}

/// Take up a finished save (`wait`: wait for a running one).
pub fn tick(app: &mut SolveApp, wait: bool) {
    tick_published(app);
    tick_host(app);
    let Some(saving) = app.saving.as_ref() else { return };
    let outcome = if wait {
        saving.done.recv().ok()
    } else {
        match saving.done.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        }
    };
    let Some(Saving { command, .. }) = app.saving.take() else { return };
    let (r, cancelled) = match outcome {
        Some((copy, Ok(v))) => {
            if let Some(done) = copy.path.as_deref().and_then(|path| app.services.finish_saved_file.as_ref().and_then(|finish| finish(path))) {
                app.pending_exports.push(Published { command: command.into(), done, value: v, design: Some(copy) });
                return;
            }
            let previous = app.session.path.clone();
            app.session.adopt_save(&copy);
            crate::control::post_design_saved(app, &copy.document_id, previous);
            (Ok(v), false)
        }
        // Checking the bytes can take time on a synced drive. The worker asks here only for
        // the interactive Save of the design still on screen. A close waits for the answer.
        Some((copy, Err(EngineError::FileChangedOnDisk(path))))
            if command == "file.save"
                && app.session.uid == copy.uid
                && app.session.document_id == copy.document_id
                && app.session.path.as_deref() == Some(path.as_str()) =>
        {
            app.disk_prompt = true;
            return;
        }
        Some((_, Err(e))) => (Err(e.to_string()), matches!(e, EngineError::Cancelled(_))),
        None => (Err(format!("{command}: the save stopped")), false),
    };
    let outcome = match &r {
        Ok(_) => crate::operations::Outcome::Done,
        Err(_) if cancelled => crate::operations::Outcome::Cancelled,
        Err(e) => crate::operations::Outcome::Failed(crate::friendly_error(command, e)),
    };
    crate::operations::ended(app, &format!("save:{command}"), outcome);
    if cancelled {
        // Not an error: the file is as it was, and the design still has its changes to save.
        let name = solidcraft_ui_text::tr_command(command, crate::command_label(command)).to_string();
        app.set_status(tr!("operations.cancelled", name = &name), false);
    } else {
        finish_result(app, command, &r);
    }
    crate::documents::saved_for_close(app);
}

fn finish_result(app: &mut SolveApp, command: &str, result: &Result<Value, String>) {
    app.finish_command(command, result);
    offer_container(app, result);
    show_warning(app, result);
}

fn show_warning(app: &mut SolveApp, result: &Result<Value, String>) {
    if let Some(first) = result.as_ref().ok().and_then(|v| v["warnings"].as_array()).and_then(|w| w.first()).and_then(Value::as_str) {
        app.set_status(first, true);
    }
}

#[cfg(test)]
mod tests {
    use crate::tr;
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;

    type HostWrite = (String, Vec<u8>, std::sync::mpsc::Sender<Result<(), String>>);

    #[test]
    fn shared_snapshot_contains_the_design_without_saving_or_renaming_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 2, "width": 3, "height": 4})).unwrap();
        h.app.session.doc_mut().name = "../Plate/Side".into();
        let dirty = h.app.session.is_dirty();
        let snapshot = super::prepare_share_snapshot(h.app.session.scratch()).unwrap();
        let path = snapshot.0.clone();
        let (document, _) = solidcraft_engine::io::read_design_file(path.to_str().unwrap(), None::<fn(_)>).unwrap();
        assert_eq!(document.name, "../Plate/Side");
        assert_eq!(document.features.len(), h.app.session.doc.features.len());
        assert_eq!(path.file_name().unwrap(), "PlateSide.sc");
        assert!(h.app.session.path.is_none());
        assert_eq!(h.app.session.is_dirty(), dirty);
        drop(snapshot);
        assert!(!path.exists(), "only the temporary snapshot is removed when sharing ends");
    }

    #[test]
    fn native_provider_cancellation_keeps_the_live_design_unsaved() {
        let mut h = crate::scenario::Harness::new();
        h.app.session.doc_mut().name = "Live design".into();
        let original_path = h.app.session.path.clone();
        let original_dirty = h.app.session.is_dirty();
        let mut copy = h.app.session.scratch();
        copy.path = Some("/private/local-copy.sc".into());
        let (send, done) = std::sync::mpsc::channel();
        h.app.pending_exports.push(super::Published {
            command: "file.save_as".into(),
            done,
            value: json!({"path":"/private/local-copy.sc"}),
            design: Some(copy),
        });
        assert!(h.app.file_picker_busy());
        super::tick_published(&mut h.app);
        assert_eq!(h.app.pending_exports.len(), 1);
        assert_eq!(h.app.session.path, original_path);
        send.send(Err("Export cancelled".into())).unwrap();
        super::tick_published(&mut h.app);
        assert!(!h.app.file_picker_busy());
        assert_eq!(h.app.session.path, original_path);
        assert_eq!(h.app.session.is_dirty(), original_dirty);
        assert!(h.app.status.as_ref().is_some_and(|s| s.2));
    }

    fn pending_native_save(app: &mut crate::SolveApp, copy: solidcraft_engine::Session) -> std::sync::mpsc::Sender<Result<(), String>> {
        let (send, done) = std::sync::mpsc::channel();
        app.pending_exports.push(super::Published { command: "file.save_as".into(), done, value: json!({"path":copy.path}), design: Some(copy) });
        send
    }

    #[test]
    fn a_pending_native_provider_blocks_commands_and_another_save() {
        let mut h = crate::scenario::Harness::new();
        let copy = h.app.session.scratch();
        let uid = copy.uid;
        let document = h.app.session.doc.to_json();
        let _send = pending_native_save(&mut h.app, copy);
        for (command, params) in [("file.new", json!({})), ("solid.box", json!({"length":2,"width":3,"height":4}))] {
            assert_eq!(h.app.run(command, params).unwrap_err(), "a file operation is in progress");
        }
        assert!(h.app.run("document.list", json!({})).is_ok(), "read-only document discovery stays available");
        h.app.start("sketch.create");
        assert!(h.app.tool.is_none() && h.app.dialog.is_none() && h.app.session.active_sketch.is_none());
        assert!(!super::start(&mut h.app, "file.save_as", json!({"path":h.dir.join("Must not write.sc")})));
        assert!(h.app.saving.is_none());
        assert_eq!(h.app.session.uid, uid);
        assert_eq!(h.app.session.doc.to_json(), document);
    }

    #[test]
    fn native_provider_completion_only_updates_its_own_background_document() {
        for success in [false, true] {
            let mut h = crate::scenario::Harness::new();
            h.app.session.doc_mut().name = "Original draft".into();
            let uid = h.app.session.uid;
            let original = h.app.session.doc.to_json();
            let mut copy = h.app.session.scratch();
            copy.doc_mut().name = "Saved copy".into();
            copy.path = Some("/private/Saved copy.sc".into());
            copy.mark_saved();
            let send = pending_native_save(&mut h.app, copy);
            // Deliberately bypass the public busy guard: a late provider result still has
            // to find its owner if internal recovery/window work changes the shown session.
            let original_session = std::mem::take(&mut h.app.session);
            crate::documents::open_tab_behind(&mut h.app, original_session).unwrap();
            h.app.session.doc_mut().name = "Unrelated draft".into();
            let unrelated = h.app.session.doc.to_json();
            let unrelated_dirty = h.app.session.is_dirty();
            send.send(if success { Ok(()) } else { Err("Export cancelled".into()) }).unwrap();
            super::tick_published(&mut h.app);
            let owner = h.app.docs.background().find(|session| session.uid == uid).unwrap();
            if success {
                assert_eq!(owner.path.as_deref(), Some("/private/Saved copy.sc"));
                assert_eq!(owner.doc.name, "Saved copy");
                assert!(!owner.is_dirty());
            } else {
                assert!(owner.path.is_none() && owner.is_dirty());
                assert_eq!(owner.doc.to_json(), original);
            }
            assert!(h.app.session.path.is_none());
            assert_eq!(h.app.session.doc.to_json(), unrelated);
            assert_eq!(h.app.session.is_dirty(), unrelated_dirty);
            assert!(h.app.pending_exports.is_empty());
        }
    }

    #[test]
    fn native_provider_completion_requires_both_session_and_document_identity() {
        for same_uid in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let mut copy = h.app.session.scratch();
            copy.doc_mut().name = "Exported design".into();
            copy.path = Some("/private/Exported design.sc".into());
            copy.mark_saved();
            let send = pending_native_save(&mut h.app, copy);
            if same_uid {
                h.app.session.document_id = "replaced-document".into();
            } else {
                h.app.session.uid = solidcraft_engine::Session::default().uid;
            }
            h.app.session.doc_mut().name = "Different draft".into();
            let document = h.app.session.doc.to_json();
            let dirty = h.app.session.is_dirty();
            send.send(Ok(())).unwrap();
            super::tick_published(&mut h.app);
            assert!(h.app.session.path.is_none());
            assert_eq!(h.app.session.doc.to_json(), document);
            assert_eq!(h.app.session.is_dirty(), dirty);
            assert!(h.app.home.recent.is_empty());
        }
    }

    #[test]
    fn native_export_reports_completion_only_after_provider_acknowledgement() {
        let mut h = crate::scenario::Harness::new();
        let (send, done) = std::sync::mpsc::channel();
        let receiver = Rc::new(RefCell::new(Some(done)));
        h.app.services.finish_saved_file = Some(Box::new(move |path| if path == "/chosen/Part.step" { receiver.borrow_mut().take() } else { None }));
        let result = Ok(json!({"path":"/chosen/Part.step"}));
        assert!(super::publish_command(&mut h.app, "file.export", &result));
        assert!(h.app.file_picker_busy());
        assert!(!super::publish_command(&mut h.app, "file.export", &Ok(json!({"path":"/script/Part.step"}))));
        send.send(Ok(())).unwrap();
        super::tick_published(&mut h.app);
        assert!(!h.app.file_picker_busy());
        assert!(h.app.pending_exports.is_empty());
    }

    fn browser_writes(app: &mut crate::SolveApp) -> Rc<RefCell<Vec<HostWrite>>> {
        let writes = Rc::new(RefCell::new(Vec::new()));
        let pending = writes.clone();
        app.services.persist_design = Some(Box::new(move |path, bytes| {
            let (send, receive) = std::sync::mpsc::channel();
            pending.borrow_mut().push((path, bytes, send));
            receive
        }));
        writes
    }

    #[test]
    fn browser_save_refusals_leave_the_document_dirty_and_keep_its_path() {
        let mut h = crate::scenario::Harness::new();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let original = h.app.session.doc.to_json();
        for path in ["/x/part.sc", "/upload/part.sc", "/opfs/folder/part.sc", "/disk/unknown/part.sc"] {
            assert!(super::start(&mut h.app, "file.save_as", json!({"path":path})));
            let (sent_path, _, done) = writes.borrow_mut().pop().unwrap();
            assert_eq!(sent_path, path);
            done.send(Err("use Save As to choose the file again".into())).unwrap();
            super::tick(&mut h.app, false);
            assert!(h.app.session.is_dirty());
            assert!(h.app.session.path.is_none());
            assert_eq!(h.app.session.doc.to_json(), original);
            assert!(h.app.home.recent.is_empty());
            assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        }
        let allowed = h.dir.join("part.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path":allowed})));
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(h.app.session.path.as_deref(), allowed.to_str());
        h.app.run("solid.box", json!({"length":5,"width":5,"height":5,"operation":"new"})).unwrap();
        assert!(super::start(&mut h.app, "file.save", json!({})));
        let (sent_path, _, done) = writes.borrow_mut().pop().unwrap();
        assert_eq!(Some(sent_path.as_str()), allowed.to_str());
        done.send(Err("permission denied".into())).unwrap();
        super::tick(&mut h.app, false);
        assert!(h.app.session.is_dirty());
        assert_eq!(h.app.session.path.as_deref(), allowed.to_str());
    }

    #[test]
    fn a_failed_browser_save_as_leaves_the_original_background_tab_dirty() {
        let mut h = crate::scenario::Harness::new();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let uid = h.app.session.uid;
        let path = h.dir.join("Host.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path":path})));
        assert!(h.app.session.is_dirty());
        assert!(h.app.session.path.is_none() && !path.exists());
        assert!(h.app.home.recent.is_empty());
        crate::documents::new_tab(&mut h.app);
        assert_ne!(h.app.session.uid, uid, "the browser can switch designs while the host writes");
        let (sent_path, bytes, done) = writes.borrow_mut().pop().unwrap();
        assert_eq!(Some(sent_path.as_str()), path.to_str());
        assert_eq!(solidcraft_engine::io::read_design(&bytes).unwrap().features.len(), 1);
        done.send(Err("quota exceeded".into())).unwrap();
        super::tick(&mut h.app, false);
        let owner = crate::documents::open_sessions(&h.app).into_iter().find(|s| s.uid == uid).unwrap();
        assert!(owner.is_dirty() && owner.path.is_none());
        assert!(!h.app.session.is_dirty(), "the shown tab is unaffected");
        assert!(h.app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains("quota exceeded")));
        assert!(h.app.home.recent.is_empty());
    }

    /// A design file named like an English engine sentence, which German must not rewrite.
    #[cfg(unix)]
    const STITCH_FILE: &str = "Stitch result `A` remains open (boundary edges: 2).sc";

    #[cfg(unix)]
    fn said(app: &crate::SolveApp) -> String {
        app.status.as_ref().map(|status| status.0.clone()).unwrap_or_default()
    }

    /// A template saved as `.scdwg` names the file, and a design's name in the wait for an
    /// assembly's links is its name: neither is an engine sentence, so both stay as they are in German.
    #[cfg(unix)]
    #[test]
    fn rt_german_template_saved_as_scdwg_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let file = format!("{sentence}scdwg");
        let path = h.dir.join(&file).to_string_lossy().into_owned();
        h.app.finish_command("drawing.template.save", &Ok(json!({"path": path, "renamed_from": "t.json"})));
        let status = said(&h.app);
        let language = solidcraft_ui_text::Locale::for_language("de");
        assert_eq!(status, tr!(language, "drawing.template_saved_as_scdwg", name = &file));
        assert!(!status.contains(&stitch), "{status}");
    }

    #[cfg(unix)]
    #[test]
    fn rt_german_save_wait_keeps_a_stitch_diagnostic_design_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let path = h.dir.join("a.scad").to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        std::sync::Arc::make_mut(&mut h.app.session.doc).name = sentence.to_string();
        crate::edit_in_place::fake_refresh(&mut h.app, &path);
        assert!(!super::start(&mut h.app, "file.save", json!({})));
        let status = said(&h.app);
        let language = solidcraft_ui_text::Locale::for_language("de");
        assert_eq!(status, tr!(language, "ui.edit_in_place_save_waits", name = sentence));
        assert!(!status.contains(&stitch), "{status}");
    }

    /// A save says where the file went, and the file's name is shown as it is in German: for the
    /// shown tab (`file.save`), for a tab behind that was saved, and for a tab whose changes came
    /// after the file was written.
    #[cfg(unix)]
    #[test]
    fn german_save_statuses_keep_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let stitch = crate::i18n::tr_diagnostic("Stitch result `A` remains open (boundary edges: 2).");
        assert_ne!(stitch, "Stitch result `A` remains open (boundary edges: 2).", "the sample is a known engine sentence");
        // The shown tab, saved on this thread.
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let path = h.dir.join(STITCH_FILE).to_string_lossy().into_owned();
        h.app.session.path = Some(path.clone());
        h.app.finish_command("file.save", &Ok(json!({"path": path})));
        assert_eq!(said(&h.app), tr!("ui.design_saved", path = &path));
        assert!(!said(&h.app).contains(&stitch), "{}", said(&h.app));
        // A tab behind, saved by the host.
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let path = h.dir.join(STITCH_FILE).to_string_lossy().into_owned();
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": path})));
        crate::documents::new_tab(&mut h.app);
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(said(&h.app), tr!("ui.design_saved", path = &path));
        assert!(!said(&h.app).contains(&stitch), "{}", said(&h.app));
        // The shown tab, changed while the host wrote.
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let path = h.dir.join(STITCH_FILE).to_string_lossy().into_owned();
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": path})));
        h.app.run("solid.sphere", json!({"diameter":5})).unwrap();
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(said(&h.app), tr!("ui.browser_saved_earlier", path = &path));
        assert!(!said(&h.app).contains(&stitch), "{}", said(&h.app));
    }

    #[test]
    fn a_browser_save_acknowledges_the_written_revision_of_its_own_tab() {
        let mut h = crate::scenario::Harness::new();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let uid = h.app.session.uid;
        let path = h.dir.join("Host.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path":path})));
        h.app.run("solid.sphere", json!({"diameter":5})).unwrap();
        assert!(super::protects_host_recovery(&h.app, &h.app.session));
        crate::toolbar::save(&mut h.app);
        assert_eq!(writes.borrow().len(), 1);
        assert!(h.app.status.as_ref().is_some_and(|(message, _, error)| *error && message.contains("already in progress")));
        crate::documents::new_tab(&mut h.app);
        let (_, bytes, done) = writes.borrow_mut().pop().unwrap();
        assert_eq!(solidcraft_engine::io::read_design(&bytes).unwrap().features.len(), 1);
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        let owner = crate::documents::open_sessions(&h.app).into_iter().find(|s| s.uid == uid).unwrap();
        assert_eq!(owner.path.as_deref(), path.to_str());
        assert_eq!(owner.doc.features.len(), 2);
        assert!(owner.is_dirty() && super::protects_host_recovery(&h.app, owner));
        assert!(!h.app.session.is_dirty());
    }

    #[test]
    fn a_form_started_during_a_browser_save_keeps_its_recovery_copy() {
        let mut h = crate::scenario::Harness::new();
        let writes = browser_writes(&mut h.app);
        let path = h.dir.join("Host.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path":path})));
        assert!(!super::protects_host_recovery(&h.app, &h.app.session));
        h.app.run("form.prototype.create", json!({"primitive":"box"})).unwrap();
        assert!(super::protects_host_recovery(&h.app, &h.app.session));
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert!(h.app.session.forms_prototype.is_some() && h.app.session.is_dirty());
        assert!(super::protects_host_recovery(&h.app, &h.app.session));
    }

    #[test]
    fn browser_window_saves_respect_the_preview_option() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        let writes = browser_writes(&mut h.app);
        let with_preview = h.dir.join("With meshes.sc");
        let without_preview = h.dir.join("Plain.sc");
        for (params, expected) in [(json!({"path": with_preview}), true), (json!({"path": without_preview, "preview": false}), false)] {
            assert!(super::start(&mut h.app, "file.save_as", params));
            let (_, bytes, done) = writes.borrow_mut().pop().unwrap();
            let entry = b"cache/preview.bin";
            assert_eq!(bytes.windows(entry.len()).any(|name| name == entry), expected);
            done.send(Ok(())).unwrap();
            super::tick(&mut h.app, false);
        }
    }

    #[test]
    fn browser_save_and_close_waits_for_the_write_result() {
        for success in [false, true] {
            let mut h = crate::scenario::Harness::new();
            let writes = browser_writes(&mut h.app);
            h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            let path = h.dir.join("Host.sc");
            let destination = path.to_string_lossy().into_owned();
            h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(destination.clone())))));
            crate::documents::close(&mut h.app, 0, false);
            crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
            h.frames(2);
            assert!(h.app.file_picker_busy() && h.app.session.is_dirty());
            let (_, _, done) = writes.borrow_mut().pop().unwrap();
            done.send(if success { Ok(()) } else { Err("permission denied".into()) }).unwrap();
            super::tick(&mut h.app, false);
            assert!(!h.app.file_picker_busy());
            assert_eq!(h.app.session.is_dirty(), !success);
            assert_eq!(h.app.session.doc.features.is_empty(), success);
        }
    }

    #[test]
    fn a_browser_control_save_replies_only_after_persistence() {
        let mut h = crate::scenario::Harness::new();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let path = h.dir.join("Host.sc");
        let save = json!({"command":"  FILE.SAVE_AS  ","params":{"path":path}});
        for (method, params) in [("engine.batch", json!({"commands":[save.clone()]})), ("engine.script", json!([save.clone()]))] {
            let (request, reply) = crate::control::ControlRequest::new(method, params);
            h.app.run_control(&h.ctx, request);
            assert!(reply.try_recv().unwrap()["error"].as_str().unwrap().contains("standalone"));
            assert!(writes.borrow().is_empty() && h.app.session.is_dirty());
        }
        let (request, reply) = crate::control::ControlRequest::new("engine.execute", save);
        h.app.run_control(&h.ctx, request);
        assert!(reply.try_recv().is_err());
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(reply.try_recv().unwrap()["ok"], true);
        assert!(!h.app.session.is_dirty());
    }

    #[test]
    fn a_pending_save_blocks_feature_computation_and_completed_transaction_adoption() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        h.app.finish_sketch();
        h.app.start("solid.extrude");
        h.frames(2);
        let dialog = h.app.dialog.as_ref().unwrap().clone();
        let cmds = crate::dialogs::apply_commands(&h.app, &dialog).unwrap();
        let prepared = h.app.session.scratch().compute_commands(&cmds, None).unwrap();
        let document = h.app.session.doc.clone();
        let history = h.app.session.undo.len();
        let (_save_finish, save_done) = std::sync::mpsc::channel();
        h.app.saving = Some(super::Saving { command: "file.save", done: save_done, progress: Default::default() });
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        assert!(crate::dialogs::begin_applying(&h.app, &dialog).is_none());
        assert!(crate::dialogs::run_dialog(&mut h.app, &dialog).unwrap_err().contains("file operation"));
        let (finish, done) = std::sync::mpsc::channel();
        h.app.applying = Some(crate::dialogs::Applying {
            done,
            ready: None,
            seen: true,
            started: crate::now_ms(),
            cmds,
            progress: Default::default(),
            quality: Default::default(),
        });
        finish.send(Ok(prepared)).ok().unwrap();
        // Run just the dialog, without the normal frame's save polling.
        let mut out = h.ctx.run_ui(Default::default(), |ui| crate::dialogs::show(&mut h.app, ui.ctx()));
        // Not drawn: discard the texture updates explicitly.
        out.textures_delta.clear();
        assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), history);
        assert!(h.app.dialog.as_ref().unwrap().error.as_ref().unwrap().contains("file operation"));
    }

    /// #19328: the window's saves keep the bodies' display meshes for file browsers (Quick
    /// Look's 3D view), deflated; a save that asks for no preview still leaves them out.
    #[test]
    fn saves_keep_display_meshes_for_file_browsers() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frames(2);
        let saved = |h: &mut crate::scenario::Harness, name: &str, extra: Value| {
            let path = h.dir.join(name);
            let mut params = json!({"path": path.to_string_lossy()});
            if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
                params.extend(extra.clone());
            }
            super::start(&mut h.app, "file.save_as", params);
            super::tick(&mut h.app, true);
            let bytes = std::fs::read(&path).unwrap();
            bytes.windows(b"cache/preview.bin".len()).any(|entry| entry == b"cache/preview.bin")
        };
        assert!(saved(&mut h, "With meshes.sc", json!({})));
        assert!(!saved(&mut h, "Plain.sc", json!({"preview": false})));
    }

    /// #6003: an agent's `engine.script` that arrives while the window's Save is being written
    /// waits for the save, as the other design-changing requests do, and runs after it: the
    /// file has the design as it was when Save was pressed, and the script's change is left
    /// unsaved. Before, the script ran at once, and taking up the save marked its change saved.
    #[test]
    fn a_script_waits_for_a_save_being_written() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let path = h.dir.join("Plate.solidcraft");
        // The save, written on a worker, finishes when the test says.
        let mut copy = h.app.session.scratch();
        copy.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
        let (finish, done) = std::sync::mpsc::channel();
        h.app.saving = Some(super::Saving { command: "file.save_as", done, progress: Default::default() });
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (req, reply) = crate::control::ControlRequest::new("engine.script", json!([{"command": "solid.sphere", "params": {"diameter": 4}}]));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(reply.try_recv().is_err(), "held while the save is written");
        assert_eq!(h.app.session.doc.features.len(), 1);
        finish.send((copy, Ok(json!({})))).unwrap();
        super::tick(&mut h.app, false);
        assert!(h.app.saving.is_none() && !h.app.session.is_dirty());
        h.app.drain_control(&h.ctx);
        assert!(reply.try_recv().is_ok(), "run once the save is taken up");
        assert_eq!(h.app.session.doc.features.len(), 2);
        assert!(h.app.session.is_dirty(), "the script's change is not in the file");
    }

    /// #6003: a save is taken up as saved only for the design it wrote. A design changed while
    /// the save was being written keeps its file and name from the save, but stays unsaved.
    #[test]
    fn a_design_changed_during_its_save_stays_unsaved() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let path = h.dir.join("Plate.solidcraft");
        let mut copy = h.app.session.scratch();
        copy.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
        let (finish, done) = std::sync::mpsc::channel();
        h.app.saving = Some(super::Saving { command: "file.save_as", done, progress: Default::default() });
        // A change that reaches the session past the window's guards.
        h.app.session.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
        finish.send((copy, Ok(json!({})))).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(h.app.session.path.as_deref(), path.to_str());
        assert_eq!(h.app.session.doc.name, "Plate");
        assert!(h.app.session.is_dirty(), "the sphere is not in the file");
    }

    #[test]
    fn closing_a_design_waits_for_the_save_workers_overwrite_prompt() {
        let mut h = crate::scenario::Harness::new();
        let path = h.dir.join("Part.sc");
        h.app.run("file.save_as", json!({"path": path})).unwrap();
        h.app.run("solid.box", json!({"length": 1, "width": 1, "height": 1})).unwrap();
        std::fs::write(&path, b"other writer").unwrap();
        crate::documents::close(&mut h.app, 0, false);
        crate::documents::answer_prompt(&mut h.app, crate::documents::Answer::Save);
        assert!(h.app.saving.is_some() && !h.app.disk_prompt);
        super::tick(&mut h.app, true);
        assert!(h.app.disk_prompt && crate::documents::saving_to_close(&h.app));
        assert_eq!(std::fs::read(&path).unwrap(), b"other writer");
        crate::open_elsewhere::answer_disk(&mut h.app, crate::open_elsewhere::DiskAnswer::Overwrite);
        super::tick(&mut h.app, true);
        assert!(h.app.session.path.is_none(), "the saved tab has closed");
        let saved = std::fs::read(path).unwrap();
        assert_eq!(solidcraft_engine::io::read_design(&saved).unwrap().features.len(), 1);
    }

    /// #3044: Save writes on a worker while the window keeps drawing; the design waits (commands
    /// are refused) until the save is taken up, which leaves it saved under its file, in the
    /// recent files, with the command echoed, as a save run here does.
    #[test]
    fn save_writes_on_a_worker_and_is_taken_up_like_a_save_here() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let path = h.dir.join("Plate.solidcraft");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()})), "under way on a worker");
        assert!(h.app.file_picker_busy() && h.app.run("solid.sphere", json!({"diameter": 4})).is_err(), "the design waits for it");
        h.frame();
        h.settle();
        assert!(h.app.saving.is_none() && !h.app.session.is_dirty());
        assert_eq!(h.app.session.path.as_deref(), path.to_str());
        assert_eq!(h.app.session.doc.name, "Plate");
        assert!(h.app.home.recent.iter().any(|r| r.as_str() == path.to_str().unwrap()), "{:?}", h.app.home.recent);
        assert!(h.app.session.log.iter().any(|l| l.contains("Save As")), "{:?}", h.app.session.log);
        // A failing save reports why, and leaves the changes unsaved.
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let bad = h.dir.join("missing").join("x.solidcraft");
        super::start(&mut h.app, "file.save_as", json!({"path": bad.to_string_lossy()}));
        super::tick(&mut h.app, true);
        assert!(h.app.session.is_dirty() && h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
    }

    /// A save written on a worker posts exactly one `design.saved` when it is taken up.
    #[test]
    fn a_worker_save_posts_one_design_saved() {
        static WATCH: crate::control::DocumentWatch = crate::control::DocumentWatch::new();
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let sub = WATCH.join();
        let cursor = sub.from();
        let path = h.dir.join("Worker.solidcraft");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()})), "under way on a worker");
        h.frame();
        h.settle();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let next = WATCH.next(&(String::new(), 0), cursor, &stop, std::time::Duration::ZERO);
        let saved: Vec<_> = next.events.iter().filter(|e| e["event"] == "design.saved").collect();
        assert_eq!(saved.len(), 1, "{:?}", next.events);
        assert_eq!(saved[0]["params"]["path"].as_str(), path.to_str(), "{}", saved[0]);
        assert!(saved[0]["params"]["previous_path"].is_null(), "{}", saved[0]);
        drop(sub);
    }

    #[test]
    fn an_unsigned_save_of_a_signed_design_says_the_earlier_signature_does_not_cover_it() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session.path = Some("/work/Signed.sc".into());
        h.app.session.provenance_chain = Some(solidcraft_engine::io::ProvenanceChain { records: vec![vec![1, 2, 3]], truncated: false });
        h.app.finish_command("file.save", &Ok(json!({"path": "/work/Signed.sc"})));
        let (text, _, error) = h.app.status.as_ref().expect("the save says where it went");
        assert!(text.contains("earlier signature") && text.contains("does not cover"), "{text}");
        assert!(!error);
    }

    /// A save can be cancelled until its file is replaced: a cancelled save writes nothing, and
    /// the design keeps its changes to save. From the operations panel (here `ui.operations`) its
    /// row's X stops it, and it ends cancelled, not as an error.
    #[test]
    fn a_save_cancelled_before_its_file_is_replaced_writes_nothing() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let path = h.dir.join("Cancelled.solidcraft");
        // The engine: a watched save asked to stop writes nothing.
        let stop = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        stop.cancel();
        let r = solidcraft_engine::doc::progress::watch(stop, || h.app.session.execute("file.save_as", &json!({"path": path.to_string_lossy()})));
        assert!(matches!(r, Err(solidcraft_engine::EngineError::Cancelled(_))), "{r:?}");
        assert!(!path.exists() && h.app.session.is_dirty() && h.app.session.path.is_none());
        // The window: a save under way is a row with a working X.
        let (finish, done) = std::sync::mpsc::channel();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        h.app.saving = Some(super::Saving { command: "file.save_as", done, progress: progress.clone() });
        let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
        assert_eq!(listed["operations"][0]["key"], "save:file.save_as", "{listed}");
        assert_eq!(listed["operations"][0]["cancellable"], true, "{listed}");
        crate::operations::control(&mut h.app, &json!({"cancel": "save:file.save_as"})).unwrap();
        assert!(progress.is_cancelled(), "the worker is asked to stop");
        let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
        assert_eq!(listed["operations"][0]["cancelling"], true, "{listed}");
        h.frame();
        let shown = |h: &crate::scenario::Harness| {
            h.app.operations.rows(crate::operations::frame_ms(&h.ctx)).find(|(r, _)| r.key == "save:file.save_as").and_then(|(r, _)| r.status())
        };
        assert_eq!(shown(&h), Some(solidcraft_ui_text::tr_by_id("operations.cancelling").to_string()), "drawn while it stops");
        // The worker stops before replacing the file: cancelled, not an error, still unsaved.
        finish.send((h.app.session.scratch(), Err(solidcraft_engine::EngineError::Cancelled("file.save_as".into())))).unwrap();
        super::tick(&mut h.app, false);
        assert!(h.app.saving.is_none() && h.app.session.is_dirty() && !path.exists());
        assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| !error), "{:?}", h.app.status);
        let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
        assert_eq!(listed["finished"][0]["outcome"], "cancelled", "{listed}");
        // Its row fades out saying it was cancelled, not still cancelling.
        h.frame();
        assert_eq!(shown(&h), Some(solidcraft_ui_text::tr_by_id("operations.stopped").to_string()));
    }

    /// A design holding binary data (here a plugin's file) can't be a plain JSON design: Save As
    /// .json is refused, writes nothing, keeps the design unsaved, and its toast offers Save as .sc.
    #[test]
    fn a_json_save_of_binary_data_is_refused_and_offers_a_container() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.session.doc_mut().plugin_data.insert("gears/blobs/table.bin".into(), vec![0, 1, 2, 255].into());
        let path = h.dir.join("Gears.json");
        super::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()}));
        super::tick(&mut h.app, true);
        assert!(!path.exists() && h.app.session.is_dirty(), "nothing written, nothing lost");
        let (text, _, error) = h.app.status.clone().unwrap();
        assert!(error && text.contains("plugin files"), "{text}");
        assert!(h.app.status_save_sc, "the toast offers Save as .sc");
        h.frame();
        // Any other message takes the offer away.
        h.app.set_status("Saved", false);
        assert!(!h.app.status_save_sc);
    }

    #[test]
    fn display_user_path_preserves_native_paths_and_strips_browser_virtual_mounts() {
        for native in [
            r"D:\Downloads\Flute key.sc",
            r"C:\Users\name\My Folder\part.sc",
            r"\\server\share\My Part.sc",
            "/home/user/My Designs/part.sc",
            "/Users/alice/Downloads/Flute key.sc",
            "/tmp/solidcraft/Bracket.sc",
            "part.step",
        ] {
            assert_eq!(crate::display_user_path(native), native, "{native}");
        }
        assert_eq!(crate::display_user_path("/disk/1a2191f9b73-1f28c3be09888/Flute key.sc"), "Flute key.sc");
        assert_eq!(crate::display_user_path("/disk/abc123/Sub Folder/Flute key.sc"), "Sub Folder/Flute key.sc");
        assert_eq!(crate::display_user_path("/opfs/Flute key.sc"), "Flute key.sc");
        assert_eq!(crate::display_user_path("/opfs/Sub Folder/Flute key.sc"), "Sub Folder/Flute key.sc");
        assert_eq!(crate::display_user_path("/downloads/Bracket.step"), "Bracket.step");
        assert_eq!(crate::display_user_path("/upload/Bracket.step"), "Bracket.step");
        for malformed in [
            "/disk/",
            "/disk/id",
            "/disk/id/",
            "/disk//Flute key.sc",
            "/disk/id//Flute key.sc",
            "/disk/design.solidcraft",
            "/opfs/",
            "/downloads/",
            "/upload/",
        ] {
            assert_eq!(crate::display_user_path(malformed), malformed, "{malformed}");
        }
    }

    /// #22699: saving through a browser virtual mount (`/disk/<id>/...` or `/opfs/...`) shows
    /// the human-readable file name in the save toast without leaking the synthetic mount prefix,
    /// while native desktop paths stay intact.
    #[test]
    fn browser_disk_save_toast_strips_virtual_mount_and_native_keeps_full_path() {
        let mut h = crate::scenario::Harness::new();
        let writes = browser_writes(&mut h.app);
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let disk_path = "/disk/1a2191f9b73-1f28c3be09888/Flute key.sc";
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": disk_path})));
        let (sent_path, _, done) = writes.borrow_mut().pop().unwrap();
        assert_eq!(sent_path, disk_path);
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(h.app.session.path.as_deref(), Some(disk_path));
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Saved Flute key.sc", false)));

        // Browser OPFS save also strips its internal prefix.
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": "/opfs/Flute key.sc"})));
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Saved Flute key.sc", false)));

        // Background-tab completion and dirty-during-save notices strip `/disk/<id>/` too.
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": disk_path})));
        crate::documents::new_tab(&mut h.app);
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Saved Flute key.sc", false)));

        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": disk_path})));
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut h.app, false);
        assert_eq!(
            h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)),
            Some(("Saved Flute key.sc. Newer changes are still unsaved.", false))
        );

        // Native desktop paths (Windows drive letters & spaces, Unix paths) remain unchanged.
        let mut native = crate::scenario::Harness::new();
        for path in [r"D:\Downloads\Flute key.sc", "/home/user/My Designs/Flute key.sc"] {
            native.app.session.path = Some(path.into());
            native.app.finish_command("file.save", &Ok(json!({"path": path})));
            let expected = format!("Saved {path}");
            assert_eq!(native.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((expected.as_str(), false)));
        }

        // Export toasts strip `/downloads/` while keeping native paths intact.
        crate::toolbar::exported(&mut h.app, "/downloads/Flute key.step", &json!({}));
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Exported Flute key.step", false)));
        crate::toolbar::exported(&mut h.app, r"D:\Downloads\Flute key.step", &json!({}));
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((r"Exported D:\Downloads\Flute key.step", false)));
    }
}
