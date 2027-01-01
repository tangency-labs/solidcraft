//! Save and Save As off the window's thread (#3044): writing a large design (and the model a
//! save keeps with it) takes long enough that the window must keep drawing meanwhile. The
//! command runs on a copy of the session on a worker; the design waits for it like it waits for
//! a file picker, and the outcome is taken up as running the command here would have left it.

use serde_json::Value;
use solidcraft_engine::Session;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use crate::SolveApp;

/// A save being written on a worker thread.
pub struct Saving {
    command: &'static str,
    done: SaveDone,
    /// How far the file is written, and its Cancel: until the file is replaced, a cancelled save
    /// leaves the file and its backup as they were, and the design unsaved.
    pub(crate) progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    /// An agent's save (#29137): answered once it is taken up. Boxed: a save still under way is
    /// handed back by `take_outcome`, and most saves are the window's own.
    request: Option<Box<ControlSave>>,
    /// Where the window's Save As is writing.
    save_as: Option<String>,
}

/// How the window's Save As ended, for the host's file dialogs
/// ([`crate::Services::save_as_ended`]).
#[derive(Clone, Debug, PartialEq)]
pub enum SaveAsEnd {
    /// Written to this path.
    Written(String),
    /// The chosen folder can't take the file; the message named this folder to try instead.
    Refused { try_folder: String },
}

/// What an agent's save, sent through the control channel, is answered and taken up with.
pub(crate) struct ControlSave {
    pub(crate) reply: Sender<Value>,
    /// The command's params, as `SolveApp::run` would have taken them.
    pub(crate) params: Value,
    pub(crate) check: Option<solidcraft_engine::schema::ParamCheck>,
    /// The caller's folders, which what the save is taken up with stays within.
    pub(crate) scope: Option<solidcraft_engine::io::vfs::PathScope>,
    pub(crate) chat_turn: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// The batch this save is the last step of: answered as the batch once the save is taken up.
    pub(crate) batch: Option<Box<crate::control::BatchTail>>,
    /// True when the design's `also_export` formats were already written by the save worker
    /// (background saves and batch tail saves), false when `also_export::after_save` should run.
    pub(crate) exported_with_save: bool,
}

/// An off-thread `file.save` or `file.save_as` started for a background tab (#35348).
pub(crate) struct BackgroundSaveJob {
    pub(crate) command: &'static str,
    pub(crate) params: Value,
    pub(crate) check: Option<solidcraft_engine::schema::ParamCheck>,
    pub(crate) scope: Option<solidcraft_engine::io::vfs::PathScope>,
    pub(crate) progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    pub(crate) outcome: Receiver<(Session, solidcraft_engine::Result<Value>)>,
    pub(crate) done: Receiver<Option<Value>>,
}

/// Follow-up work (`edit_in_place::on_file_saved`) collected from a completed background tab save
/// and run once the `docs` borrow ends.
pub(crate) struct BackgroundSaveFollowup {
    command: &'static str,
    copy: Session,
}

struct PreparedControlSave {
    params: Value,
    check: Option<solidcraft_engine::schema::ParamCheck>,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
}

struct SpawnControlSave {
    command: &'static str,
    params: Value,
    check: Option<solidcraft_engine::schema::ParamCheck>,
    progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    language: String,
    defer_also_export: bool,
    on_done: Option<Sender<Option<Value>>>,
    #[cfg(test)]
    gate: Option<std::sync::Arc<std::sync::Mutex<Receiver<()>>>>,
}

/// The agent's `engine.batch` request the window runs (`control::handle_saving_off_thread`):
/// what a save as its last step is answered with when it is written on the worker.
pub(crate) struct BatchCaller {
    reply: Sender<Value>,
    check: Option<solidcraft_engine::schema::ParamCheck>,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    chat_turn: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl BatchCaller {
    /// The caller of `req`; `None` when `control::handle` refuses it before it runs.
    pub(crate) fn of(app: &SolveApp, req: &crate::control::ControlRequest) -> Option<Self> {
        let scope = crate::control::request_scope_for_control(&app.session, req).ok()?;
        let check = crate::control::request_param_check(&req.method, &req.params).ok()?;
        Some(Self { reply: req.reply.clone(), check, scope, chat_turn: req.chat_turn.clone() })
    }
}

enum SaveDone {
    Single(Receiver<(Session, solidcraft_engine::Result<Value>)>),
    /// `unlanded`: why a part drag's release behind another tab was refused ([`land_behind`]).
    All {
        done: Receiver<Vec<SaveAllOutcome>>,
        skipped: Vec<SaveAllSkippedEntry>,
        unlanded: Option<String>,
    },
}

enum SaveFinished {
    Single(Box<Option<(Session, solidcraft_engine::Result<Value>)>>),
    All { outcomes: Option<Vec<SaveAllOutcome>>, skipped: Vec<SaveAllSkippedEntry>, unlanded: Option<String> },
}

struct SaveAllSkippedEntry {
    reason: &'static str,
}

struct SaveAllTarget {
    uid: u64,
    document_id: String,
    previous_path: Option<String>,
    name: String,
    copy: Session,
}

struct SaveAllOutcome {
    uid: u64,
    document_id: String,
    previous_path: Option<String>,
    name: String,
    copy: Session,
    result: Result<Value, String>,
    cancelled: bool,
}

impl Saving {
    pub(crate) fn single(
        command: &'static str,
        done: Receiver<(Session, solidcraft_engine::Result<Value>)>,
        progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    ) -> Self {
        Self { command, done: SaveDone::Single(done), progress, request: None, save_as: None }
    }
}

pub type PersistDesign = Box<dyn Fn(String, Vec<u8>) -> Receiver<Result<(), String>>>;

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
    /// The command writing: `file.save`, `file.save_as`, or `file.save_all`.
    pub(crate) fn command(&self) -> &'static str {
        self.command
    }

    fn take_outcome(self, wait: bool) -> Result<(SaveFinished, Option<Box<ControlSave>>), Self> {
        let Self { command, done, progress, request, save_as } = self;
        match done {
            SaveDone::Single(rx) => {
                let outcome = if wait {
                    rx.recv().ok()
                } else {
                    match rx.try_recv() {
                        Ok(outcome) => Some(outcome),
                        Err(TryRecvError::Empty) => {
                            return Err(Self { command, done: SaveDone::Single(rx), progress, request, save_as });
                        }
                        Err(TryRecvError::Disconnected) => None,
                    }
                };
                Ok((SaveFinished::Single(Box::new(outcome)), request))
            }
            SaveDone::All { done, skipped, unlanded } => {
                let outcomes = if wait {
                    done.recv().ok()
                } else {
                    match done.try_recv() {
                        Ok(outcomes) => Some(outcomes),
                        Err(TryRecvError::Empty) => {
                            return Err(Self { command, done: SaveDone::All { done, skipped, unlanded }, progress, request, save_as });
                        }
                        Err(TryRecvError::Disconnected) => None,
                    }
                };
                Ok((SaveFinished::All { outcomes, skipped, unlanded }, request))
            }
        }
    }
}

/// Run `file.save` or `file.save_as` with `params`. On the desktop it runs on a worker and is
/// taken up by [`tick`]. A browser host acknowledges its own write through the same tick.
/// Returns true while the save is under way.
pub fn start(app: &mut SolveApp, command: &'static str, mut params: Value) -> bool {
    crate::joint_drag::land(app);
    // A plain-JSON save of a design holding images is refused before any save starts: the
    // refusal depends only on the design, so it never waits behind a save worker (#28675).
    if let Some(e) = json_refused(app, &params) {
        finish_result(app, command, &Err(e), None);
        return false;
    }
    // An assembly reading its links for a part edited in place takes them up when the read is
    // done: a save before then would record a design that is about to change as saved.
    if let Some(name) = crate::edit_in_place::refreshing_assembly(app) {
        app.set_localized_status(tr!("ui.edit_in_place_save_waits", name = &name), true);
        return false;
    }
    // Nor one that leaves out a move the user made while its file was picked ([`crate::toolbar::save`] waits).
    if crate::weld_wait::refuses(app) {
        return false;
    }
    // The window's saves keep the bodies' display meshes, so a file browser can show the model
    // in 3D (Quick Look on macOS, #19328). An explicit `preview` wins.
    // The window's saves compress the saved model at the design's own level, else as Preferences
    // says, or as the organization's policy set that preference (#19988). An explicit
    // `cache_level` wins. Nothing is shown.
    window_defaults(&mut params, &app.session, app.preferences.saved_model_compression.level());
    if app.services.persist_design.is_some() {
        return match start_host(app, command, params, None, None) {
            Ok(()) => true,
            Err(e) => {
                finish_result(app, command, &Err(e), None);
                false
            }
        };
    }
    let save_as = params.get("path").and_then(Value::as_str).filter(|_| command == "file.save_as").map(str::to_owned);
    // A save keeps print faces only when the user keeps them (#11512).
    crate::print_face_ui::sync(&mut app.session, &app.preferences);
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.chat_jobs.prune_draining_saves(&mut app.session);
        if app.saving.is_none() && !app.chat_jobs.is_saving() && app.file_picker.is_none() && !app.file_load_holds() {
            let mut copy = app.session.scratch();
            // The copy has no file: the command saves to this session's (and names the design after it).
            copy.path.clone_from(&app.session.path);
            // This is the user's own Save: only this path may sign with the keyring.
            copy.signing_allowed = true;
            let (tx, rx) = std::sync::mpsc::channel();
            // The design's Also save as files are written after the save, by `also_export`.
            let mut given = params.clone();
            crate::also_export::not_in_the_save(&mut given);
            let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
            let watching = progress.clone();
            // The save's notices are in the window's language, as an open's are.
            let language = app.preferences.language.clone();
            let job = solidcraft_engine::kernel::kernel_thread("save").spawn(move || {
                let _language = solidcraft_ui_text::scope(&language);
                let result = solidcraft_engine::doc::progress::watch(watching, || copy.execute(command, &given));
                let _ = tx.send((copy, result));
            });
            if job.is_ok() {
                app.saving = Some(Saving { save_as, ..Saving::single(command, rx, progress) });
                return true;
            }
            // No worker could start: check before the synchronous save so it can still offer a copy.
            if command == "file.save" && params.get("overwrite").and_then(Value::as_bool) != Some(true) && app.session.disk_changed() {
                app.disk_prompt = true;
                return false;
            }
        }
    }
    let r = {
        let _language = solidcraft_ui_text::scope(&app.preferences.language);
        app.run(command, params)
    };
    if let Some(path) = &save_as
        && let Some(folder) = save_as_ended(app, path, r.as_ref().err().map(String::as_str))
        && let Err(e) = &r
    {
        say_try_folder(app, &crate::friendly_error(command, e), &folder);
    }
    offer_container(app, &r);
    false
}

fn parse_control_save(session: &Session, req: &crate::control::ControlRequest) -> Option<PreparedControlSave> {
    let scope = crate::control::request_scope_for_control(session, req).ok()?;
    let check = crate::control::request_param_check(&req.method, &req.params).ok()?;
    // The fields `control::handle` takes off before it reads the command.
    let mut given = req.params.clone();
    if let Some(fields) = given.as_object_mut() {
        for field in ["allow_paths", "design_folders", "allow_open_design", "param_check", "document"] {
            fields.remove(field);
        }
    }
    let execute = crate::control_params::parse::<crate::control_params::Execute>(&given).ok()?;
    Some(PreparedControlSave { params: execute.params(), check, scope })
}

fn spawn_control_save(session: &Session, spec: SpawnControlSave) -> Option<Receiver<(Session, solidcraft_engine::Result<Value>)>> {
    let SpawnControlSave {
        command,
        params,
        check,
        progress,
        language,
        defer_also_export,
        on_done,
        #[cfg(test)]
        gate,
    } = spec;
    let mut copy = session.scratch();
    // The copy has no file: the command saves to this session's, as the window's Save does.
    copy.path.clone_from(&session.path);
    copy.signing_allowed = session.signing_allowed;
    if let Some(level) = check {
        copy.param_check = level;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    // Foreground agent saves defer implicit `metadata.also_export` to `also_export::after_save`;
    // background tab saves run implicit exports on this worker inside `files.run` so the reply
    // preserves `also_exported` results and enforces the caller's VFS scope.
    let mut run = params;
    if defer_also_export {
        crate::also_export::not_in_the_save(&mut run);
    }
    let watching = progress;
    let files = solidcraft_engine::io::vfs::ThreadContext::current();
    let job = solidcraft_engine::kernel::kernel_thread("save").spawn(move || {
        #[cfg(test)]
        if let Some(gate) = gate
            && let Ok(gate) = gate.lock()
        {
            let _ = gate.recv();
        }
        #[cfg(feature = "usage-stats")]
        let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);
        let _language = solidcraft_ui_text::scope(&language);
        let result = files.run(|| solidcraft_engine::doc::progress::watch(watching, || copy.execute(command, &run)));
        let _ = tx.send((copy, result));
        if let Some(done) = on_done {
            let _ = done.send(None);
        }
    });
    job.is_ok().then_some(rx)
}

/// An agent's `file.save` or `file.save_as` (`engine.execute` through the control channel), written
/// on the worker the window's own saves are written on (#29137), with the agent's params as they
/// are: no preview or compression the window adds, and no signing, which only the window's Save
/// may do. The design is prepared here as `SolveApp::run` prepares it for a command; the worker
/// writes a copy of it within the caller's folders and in this thread's language; and [`tick`]
/// takes the save up and answers as running it here would have. False when it does not start (a
/// request `control::handle` refuses, a view that can't be synced, no thread): the request then
/// runs here, as before, and gives its own answer.
pub(crate) fn start_control(app: &mut SolveApp, command: &'static str, req: &crate::control::ControlRequest) -> bool {
    let Some(PreparedControlSave { params, check, scope }) = parse_control_save(&app.session, req) else { return false };
    let Some((rx, progress)) = solidcraft_engine::io::vfs::scoped(scope.clone(), || start_worker(app, command, &params, check)) else { return false };
    let request =
        ControlSave { reply: req.reply.clone(), params, check, scope, chat_turn: req.chat_turn.clone(), batch: None, exported_with_save: false };
    app.saving = Some(Saving { command, done: SaveDone::Single(rx), progress, request: Some(Box::new(request)), save_as: None });
    true
}

/// The last step of an agent's `engine.batch`, a save, written on the worker as [`start_control`]
/// writes an agent's save sent alone; `control::batch_saved` makes the batch's reply once
/// [`tick`] takes the save up. Runs within the caller's folders, as the batch does. Hands the
/// batch back when the save does not start: it then runs here, as before.
pub(crate) fn start_batch_save(
    app: &mut SolveApp,
    command: &'static str,
    params: Value,
    caller: BatchCaller,
    batch: Box<crate::control::BatchTail>,
) -> Result<(), Box<crate::control::BatchTail>> {
    let BatchCaller { reply, check, scope, chat_turn } = caller;
    let mut worker_params = params.clone();
    let mut exported_with_save = false;
    if worker_params.get("also_export").is_none_or(Value::is_null) {
        let formats = app.session.doc.metadata.also_export();
        if !formats.is_empty()
            && let Some(given) = worker_params.as_object_mut()
        {
            given.insert("also_export".into(), serde_json::json!(formats));
            exported_with_save = true;
        }
    }
    let Some((rx, progress)) = start_worker(app, command, &worker_params, check) else { return Err(batch) };
    let request = ControlSave { reply, params, check, scope, chat_turn, batch: Some(batch), exported_with_save };
    app.saving = Some(Saving { command, done: SaveDone::Single(rx), progress, request: Some(Box::new(request)), save_as: None });
    Ok(())
}

type Written = (Receiver<(Session, solidcraft_engine::Result<Value>)>, std::sync::Arc<solidcraft_engine::doc::progress::Progress>);

/// Start writing an agent's save of the design on screen on the worker: where its outcome comes,
/// and its progress. `None` when it does not start.
fn start_worker(app: &mut SolveApp, command: &'static str, params: &Value, check: Option<solidcraft_engine::schema::ParamCheck>) -> Option<Written> {
    // What `control::dispatch` and `SolveApp::run` do before a save runs.
    crate::joint_drag::land(app);
    crate::render_workspace::sync_backend(app);
    crate::sketch_view::sync(app).ok()?;
    crate::plugins::sync_policy(app);
    app.session.set_validation(app.preferences.validation);
    crate::workspace::command_receiver(app, command, params).ok()?;
    crate::print_face_ui::sync(&mut app.session, &app.preferences);
    crate::dialogs_library::sync(&mut app.session, &app.preferences);
    let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
    let rx = spawn_control_save(
        &app.session,
        SpawnControlSave {
            command,
            params: params.clone(),
            check,
            progress: progress.clone(),
            language: solidcraft_ui_text::language().to_owned(),
            defer_also_export: true,
            on_done: None,
            #[cfg(test)]
            gate: None,
        },
    )?;
    Some((rx, progress))
}

/// Start an off-thread `file.save` or `file.save_as` for a background tab (#35348), reusing the
/// same snapshot, VFS scope, and `"save"` worker path as [`start_control`]. Returns `None` when
/// the request cannot start off-thread (invalid params/scope, thread spawn failure) so the caller
/// falls back to the synchronous background handler.
pub(crate) fn start_background_control(
    session: &mut Session,
    preferences: &crate::prefs::Prefs,
    command: &'static str,
    req: &crate::control::ControlRequest,
    progress: std::sync::Arc<solidcraft_engine::doc::progress::Progress>,
    #[cfg(test)] gate: Option<std::sync::Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<BackgroundSaveJob> {
    let PreparedControlSave { params, check, scope } = parse_control_save(session, req)?;
    let background = session.background_checks();
    session.set_background_checks(false);
    session.settle_feature_checks(true);
    let started = solidcraft_engine::io::vfs::scoped(scope.clone(), || {
        crate::plugins::apply_policy(session, preferences);
        session.set_validation(preferences.validation);
        crate::print_face_ui::sync(session, preferences);
        crate::dialogs_library::sync(session, preferences);
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let outcome = spawn_control_save(
            session,
            SpawnControlSave {
                command,
                params: params.clone(),
                check,
                progress: progress.clone(),
                language: preferences.language.clone(),
                defer_also_export: false,
                on_done: Some(done_tx),
                #[cfg(test)]
                gate,
            },
        )?;
        Some((outcome, done_rx))
    });
    session.set_background_checks(background);
    let (outcome, done) = started?;
    Some(BackgroundSaveJob { command, params, check, scope, progress, outcome, done })
}

/// Take up an agent's save and answer it (#29137). On the design still on screen it is taken up
/// as `SolveApp::run` takes up a save it ran: the same `design.saved`, echo, status line, recent
/// file and reply. A tab left or closed meanwhile takes it up as it takes up the window's own
/// Save, and so does a save stopped from its row in the operations panel.
fn finish_control(app: &mut SolveApp, command: &'static str, outcome: Option<(Session, solidcraft_engine::Result<Value>)>, request: ControlSave) {
    finish_control_save(app, command, outcome, request, &format!("save:{command}"));
}

/// [`finish_control`], with an explicit operations panel key so a background tab save that moved
/// into the foreground on tab switch closes its `"agent"` row cleanly (#35348).
pub(crate) fn finish_control_save(
    app: &mut SolveApp,
    command: &'static str,
    outcome: Option<(Session, solidcraft_engine::Result<Value>)>,
    request: ControlSave,
    op_key: &str,
) {
    let ControlSave { reply, params, check, scope, chat_turn, batch, exported_with_save } = request;
    let cancelled = matches!(&outcome, Some((_, Err(solidcraft_engine::EngineError::Cancelled(_)))));
    // As a save written here says them; not when another design is shown now.
    let shown = outcome.as_ref().is_some_and(|(copy, _)| app.session.uid == copy.uid && app.session.document_id == copy.document_id);
    let before = (batch.is_none() && shown).then(|| app.session.design_revision());
    let (r, batch_reply) = solidcraft_engine::io::vfs::scoped(scope, || {
        crate::agent_chat::with_tool_request(app, chat_turn.as_ref(), |app| {
            let r = take_up_control(app, command, &params, outcome, cancelled, exported_with_save);
            // The batch it ends goes on as it goes on after a save run here.
            let batch_reply = batch.map(|batch| crate::control::batch_saved(app, *batch, r.clone()));
            (r, batch_reply)
        })
    });
    let ended = match &r {
        Ok(_) => crate::operations::Outcome::Done,
        Err(_) if cancelled => crate::operations::Outcome::Cancelled,
        Err(e) => crate::operations::Outcome::Failed(crate::friendly_error(command, e)),
    };
    crate::operations::ended(app, op_key, ended);
    let mut answer = crate::control::save_reply(batch_reply.map_or(r, Ok), check);
    if let Some(before) = before {
        crate::control::say_revisions(&mut answer, before, app.session.design_revision());
    }
    let _ = reply.send(answer);
}

/// Adopt a finished off-thread `file.save` or `file.save_as` directly into its background tab
/// slot without touching the foreground tab (#35348).
pub(crate) fn finish_background_control(
    slot: &mut crate::documents::DocSlot,
    bg: &mut crate::control::BackgroundContext<'_>,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    command: &'static str,
    outcome: Option<(Session, solidcraft_engine::Result<Value>)>,
    request: ControlSave,
) -> Option<BackgroundSaveFollowup> {
    let ControlSave { reply, check, scope, chat_turn, .. } = request;
    let cancelled = matches!(&outcome, Some((_, Err(solidcraft_engine::EngineError::Cancelled(_)))));
    let language = solidcraft_ui_text::Locale::for_language(&bg.preferences.language);
    let apply = |session: &mut Session| {
        let (r, followup) = match outcome {
            Some((copy, Ok(v))) => {
                let (document_id, path, previous_path, disk) = if session.uid == copy.uid && session.document_id == copy.document_id {
                    let previous = session.path.clone();
                    session.adopt_save(&copy);
                    let disk = session.disk.as_ref().map(|d| serde_json::json!({"len": d.len, "modified_ns": d.modified_ns.map(|n| n.to_string())}));
                    (session.document_id.clone(), session.path.clone(), previous, disk)
                } else {
                    let disk = copy.disk.as_ref().map(|d| serde_json::json!({"len": d.len, "modified_ns": d.modified_ns.map(|n| n.to_string())}));
                    (copy.document_id.clone(), copy.path.clone(), None, disk)
                };
                bg.saved_events.push(crate::control::BackgroundSavedEvent { document_id, path: path.clone(), previous_path, disk });
                if let Some(path) = path {
                    bg.saved_recent_paths.push(path);
                }
                (Ok(v), Some(BackgroundSaveFollowup { command, copy }))
            }
            Some((_, Err(e))) => (Err(e.to_string()), None),
            None => (Err(format!("{command}: the save stopped")), None),
        };
        crate::issue_report::ticket::log_command(command, &r, " on a background tab");
        match &r {
            Ok(v) => {
                if v.get("continuous").and_then(Value::as_bool) != Some(true) {
                    let label = crate::agent_label::name_in(language, command);
                    session.echo(tr!(language, "ui.command_done", command = label.as_str()));
                }
            }
            Err(e) if !cancelled => {
                session.echo(crate::friendly_error(command, e));
            }
            Err(_) => {}
        }
        (r, followup)
    };
    let before = slot.session.design_revision();
    let (r, followup) = solidcraft_engine::io::vfs::scoped(scope, || {
        if chat_turn.is_some() {
            let chat = shared_chat.unwrap_or(&mut slot.agent_chat);
            let out = crate::agent_chat::with_tool_request_on(chat, &mut slot.session, chat_turn.as_ref(), apply);
            chat.clear_model_changes();
            out
        } else {
            apply(&mut slot.session)
        }
    });
    let mut answer = crate::control::save_reply(r, check);
    crate::control::say_revisions(&mut answer, before, slot.session.design_revision());
    let _ = reply.send(answer);
    followup
}

/// Complete app-level follow-up actions for a finished background tab save once `docs` is no
/// longer mutably borrowed.
pub(crate) fn run_background_followup(app: &mut SolveApp, followup: BackgroundSaveFollowup) {
    let BackgroundSaveFollowup { command, copy } = followup;
    if command == "file.save"
        && let Some(path) = copy.path.as_deref()
    {
        crate::edit_in_place::on_file_saved(app, path, &copy.doc);
    }
}

fn take_up_control(
    app: &mut SolveApp,
    command: &'static str,
    params: &Value,
    outcome: Option<(Session, solidcraft_engine::Result<Value>)>,
    cancelled: bool,
    exported_with_save: bool,
) -> Result<Value, String> {
    let (revision, selected) = (app.session.revision, app.session.selection.clone());
    let Some((copy, result)) = outcome else {
        return app.after_command(command, params, revision, selected, Err(format!("{command}: the save stopped")));
    };
    if cancelled {
        // Not an error: the file is as it was, and the design still has its changes to save.
        let name = solidcraft_ui_text::tr_command(command, crate::command_label(command)).to_string();
        app.set_status(tr!("operations.cancelled", name = &name), false);
        return result.map_err(|e| e.to_string());
    }
    if app.session.uid == copy.uid && app.session.document_id == copy.document_id {
        let result = match result {
            Ok(v) => {
                let previous = app.session.path.clone();
                app.session.adopt_save(&copy);
                crate::control::post_design_saved(app, &copy.document_id, previous);
                // An agent's save follows the preference too, unless the save already wrote them.
                if !exported_with_save {
                    crate::also_export::after_save(app, copy, Some(params));
                }
                Ok(v)
            }
            Err(e) => Err(e.to_string()),
        };
        return app.after_command(command, params, revision, selected, result);
    }
    let (r, saved_path) = match result {
        Ok(v) => {
            let saved_path = adopt_off_screen(app, command, &copy);
            if !exported_with_save {
                crate::also_export::after_save(app, copy, Some(params));
            }
            (Ok(v), saved_path)
        }
        Err(e) => (Err(e.to_string()), None),
    };
    report_off_screen(app, command, &r, saved_path.as_deref());
    r
}

/// Take up a save of a design no longer on screen: in its tab, or, its tab closed, in the recent
/// files. The path it saved to.
fn adopt_off_screen(app: &mut SolveApp, command: &str, copy: &Session) -> Option<String> {
    if let Some((_, owner)) = crate::documents::session_by_uid_mut(app, copy.uid, &copy.document_id) {
        let previous = owner.path.clone();
        owner.adopt_save(copy);
        let saved_path = owner.path.clone();
        adopt_saved_metadata(app, copy.uid, &copy.document_id, previous);
        if command == "file.save"
            && let Some(path) = saved_path.as_deref()
        {
            crate::edit_in_place::on_file_saved(app, path, &copy.doc);
        }
        return saved_path;
    }
    if let Some(path) = copy.path.as_deref() {
        app.home.add_recent(path);
        if command == "file.save" {
            crate::edit_in_place::on_file_saved(app, path, &copy.doc);
        }
    }
    crate::control::post_design_saved_for(app, &copy.document_id, copy.path.clone(), copy.disk, None);
    copy.path.clone()
}

/// What the status line says of a save taken up off screen.
fn report_off_screen(app: &mut SolveApp, command: &str, r: &Result<Value, String>, saved_path: Option<&str>) {
    if r.is_ok() {
        if let Some(path) = saved_path {
            let status = tr!(app, "ui.design_saved", path = crate::display_user_path(path));
            app.set_localized_status(status, false);
        }
    } else {
        app.finish_host_command(command, r);
    }
    offer_container(app, r);
    show_warning(app, r);
}

/// What a window save of `design` adds where the caller said nothing: the preview meshes, and the
/// saved model compressed at the design's own level, else at `preferred`.
fn window_defaults(params: &mut Value, design: &Session, preferred: u8) {
    let level = solidcraft_engine::io::saved_model_level(None, design.doc.metadata.cache_level(), Some(preferred));
    if let Some(given) = params.as_object_mut() {
        given.entry("preview").or_insert(Value::Bool(true));
        given.entry("cache_level").or_insert(Value::from(level));
    }
}

/// Run the same host save as [`start`], applying window preview and compression defaults.
pub(crate) fn start_host_default(app: &mut SolveApp, command: &'static str, mut params: Value) -> Result<(), String> {
    window_defaults(&mut params, &app.session, app.preferences.saved_model_compression.level());
    start_host(app, command, params, None, None)
}

/// Run the same save command as native on a snapshot, then ask the host to persist it.
pub(crate) fn start_host(
    app: &mut SolveApp,
    command: &'static str,
    mut params: Value,
    reply: Option<Sender<Value>>,
    check: Option<solidcraft_engine::schema::ParamCheck>,
) -> Result<(), String> {
    if app.file_picker_busy() || app.file_load_holds() || host_pending(app, app.session.uid) {
        return Err("a file operation is in progress".into());
    }
    let persist = app.services.persist_design.as_ref().ok_or("no host design storage")?;
    // The browser keeps only the design file: no Also save as files beside it.
    crate::also_export::not_in_the_save(&mut params);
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
        if let Some(path) = copy.path.as_deref() {
            crate::edit_in_place::on_file_saved(app, path, &copy.doc);
        }
        value
    });
    if active || result.is_err() {
        app.finish_host_command(command, &result);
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
    take_up_saves(app, wait);
    // `wait` is the app closing: the Also save as files of this save, or of one taken up just
    // before, are written too, or they would end with the process.
    if wait {
        crate::also_export::finish(app);
    }
}

fn take_up_saves(app: &mut SolveApp, wait: bool) {
    tick_host(app);
    let Some(saving) = app.saving.take() else { return };
    let command = saving.command;
    let save_as = saving.save_as.clone();
    let finished = match saving.take_outcome(wait) {
        Ok((SaveFinished::Single(outcome), Some(request))) => return finish_control(app, command, *outcome, *request),
        Ok((finished, _)) => finished,
        Err(pending) => {
            app.saving = Some(pending);
            return;
        }
    };
    match finished {
        SaveFinished::Single(outcome) => {
            let mut active_outcome = true;
            let mut background_saved_path: Option<String> = None;
            let (r, cancelled) = match *outcome {
                Some((copy, Ok(v))) => {
                    active_outcome = app.session.uid == copy.uid && app.session.document_id == copy.document_id;
                    if active_outcome {
                        let previous = app.session.path.clone();
                        app.session.adopt_save(&copy);
                        crate::control::post_design_saved(app, &copy.document_id, previous);
                    } else {
                        background_saved_path = adopt_off_screen(app, command, &copy);
                    }
                    // The design file is written: Also save as STL, 3MF and STEP go on a worker.
                    crate::also_export::after_save(app, copy, None);
                    (Ok(v), false)
                }
                // Checking the bytes can take time on a synced drive. The worker asks here only for
                // the interactive Save of the design still on screen. A close waits for the answer.
                Some((copy, Err(solidcraft_engine::EngineError::FileChangedOnDisk(path))))
                    if command == "file.save"
                        && app.session.uid == copy.uid
                        && app.session.document_id == copy.document_id
                        && app.session.path.as_deref() == Some(path.as_str()) =>
                {
                    app.disk_prompt = true;
                    return;
                }
                Some((copy, Err(e))) => {
                    active_outcome = app.session.uid == copy.uid && app.session.document_id == copy.document_id;
                    (Err(e.to_string()), matches!(e, solidcraft_engine::EngineError::Cancelled(_)))
                }
                None => (Err(format!("{command}: the save stopped")), false),
            };
            let outcome = match &r {
                Ok(_) => crate::operations::Outcome::Done,
                Err(_) if cancelled => crate::operations::Outcome::Cancelled,
                Err(e) => crate::operations::Outcome::Failed(crate::friendly_error(command, e)),
            };
            crate::operations::ended(app, &format!("save:{command}"), outcome);
            let try_folder = save_as.filter(|_| !cancelled).and_then(|path| save_as_ended(app, &path, r.as_ref().err().map(String::as_str)));
            if cancelled {
                // Not an error: the file is as it was, and the design still has its changes to save.
                let name = solidcraft_ui_text::tr_command(command, crate::command_label(command)).to_string();
                app.set_status(tr!("operations.cancelled", name = &name), false);
            } else if active_outcome {
                finish_result(app, command, &r, try_folder.as_deref());
            } else {
                report_off_screen(app, command, &r, background_saved_path.as_deref());
            }
            if active_outcome {
                crate::documents::saved_for_close(app);
            }
        }
        SaveFinished::All { outcomes, skipped, unlanded } => match outcomes {
            Some(outcomes) => {
                finish_save_all(app, outcomes, skipped);
                say_unlanded(app, unlanded);
            }
            None => {
                let msg = format!("{command}: the save stopped");
                crate::operations::ended(app, "save:file.save_all", crate::operations::Outcome::Failed(msg.clone()));
                app.set_status(msg, true);
            }
        },
    }
}

/// Whether a dirty tab is eligible for `file.save_all`: `None` when clean (ignored silently),
/// `Some(Ok(()))` when saveable, or `Some(Err(reason))` when dirty and skipped.
fn classify_save_all_tab(session: &Session, refreshing: bool, host_busy: bool, seen_paths: &[String]) -> Option<Result<(), &'static str>> {
    if !session.is_dirty() || session.unchanged_import() {
        return None;
    }
    if let Some(reason) = solidcraft_engine::save_all_skip_reason(session) {
        return Some(Err(reason));
    }
    if refreshing {
        return Some(Err("refreshing"));
    }
    if host_busy || session.path.as_deref().is_some_and(|p| seen_paths.iter().any(|seen| crate::documents::same_path(seen, p))) {
        return Some(Err("busy"));
    }
    Some(Ok(()))
}

fn save_all_reason_label(app: &SolveApp, reason: &str) -> &'static str {
    match reason {
        "untitled" => tr!(app, "ui.save_all_reason_untitled"),
        "read_only" => tr!(app, "ui.save_all_reason_read_only"),
        "changed_on_disk" => tr!(app, "ui.save_all_reason_changed_on_disk"),
        "active_form" => tr!(app, "ui.save_all_reason_active_form"),
        "uncaptured_position" => tr!(app, "ui.save_all_reason_uncaptured"),
        "refreshing" => tr!(app, "ui.save_all_reason_refreshing"),
        "ok_held" => tr!(app, "ui.weld.ok_held"),
        "outside_allowed_paths" => tr!(app, "ui.save_all_reason_outside_scope"),
        _ => tr!(app, "ui.save_all_reason_busy"),
    }
}

fn save_all_reasons_summary(app: &SolveApp, skipped: &[SaveAllSkippedEntry]) -> String {
    let mut labels = Vec::new();
    for entry in skipped {
        let label = save_all_reason_label(app, entry.reason);
        if !labels.contains(&label) {
            labels.push(label);
        }
    }
    labels.join(", ")
}

fn report_save_all_status(
    app: &mut SolveApp,
    saved_paths: &[String],
    skipped: &[SaveAllSkippedEntry],
    errors: &[(String, String)],
    cancelled_count: usize,
) {
    if let Some((_, first_error)) = errors.first() {
        let friendly = crate::friendly_error("file.save", first_error);
        let msg = tr!(app, "ui.save_all_failed", failed = &errors.len().to_string(), error = &friendly);
        app.set_localized_status(msg, true);
        return;
    }
    if cancelled_count > 0 && saved_paths.is_empty() {
        let name = solidcraft_ui_text::tr_command("file.save_all", crate::command_label("file.save_all")).to_string();
        app.set_status(tr!("operations.cancelled", name = &name), false);
        return;
    }
    let saved_count = saved_paths.len();
    let skipped_count = skipped.len();
    let status = match (saved_count, skipped_count) {
        (0, 0) => tr!(app, "ui.save_all_nothing").to_string(),
        (1, 0) => tr!(app, "ui.design_saved", path = crate::display_user_path(&saved_paths[0])),
        (n, 0) => tr!(app, "ui.save_all_saved", count = &n.to_string()),
        (0, k) => {
            let reasons = save_all_reasons_summary(app, skipped);
            tr!(app, "ui.save_all_none_saved", skipped = &k.to_string(), reasons = &reasons)
        }
        (n, k) => {
            let reasons = save_all_reasons_summary(app, skipped);
            tr!(app, "ui.save_all_saved_skipped", saved = &n.to_string(), skipped = &k.to_string(), reasons = &reasons)
        }
    };
    app.set_localized_status(status, false);
}

fn prune_all_draining_saves(app: &mut SolveApp) {
    app.chat_jobs.prune_draining_saves(&mut app.session);
    for slot in app.docs.background_mut() {
        slot.jobs.chat_jobs.prune_draining_saves(&mut slot.session);
    }
}

fn pending_save_uids_and_paths(app: &SolveApp) -> (Vec<u64>, Vec<String>) {
    let mut uids: Vec<u64> = app.host_saves.iter().map(|s| s.copy.uid).collect();
    let mut paths: Vec<String> = app.host_saves.iter().flat_map(|s| [s.copy.path.clone(), s.original_path.clone()].into_iter().flatten()).collect();
    if app.chat_jobs.is_saving() {
        uids.push(app.session.uid);
        paths.extend(app.chat_jobs.saving_paths().map(str::to_owned));
        if let Some(path) = app.session.path.as_deref() {
            paths.push(path.to_owned());
        }
    }
    for slot in app.docs.background_slots() {
        if slot.jobs.chat_jobs.is_saving() {
            uids.push(slot.session.uid);
            paths.extend(slot.jobs.chat_jobs.saving_paths().map(str::to_owned));
            if let Some(path) = slot.session.path.as_deref() {
                paths.push(path.to_owned());
            }
        }
    }
    (uids, paths)
}

/// The warnings of a save's `reply` that the window shows. Not that display meshes were left out:
/// the window asks for them with every save, and the design is complete without them.
fn save_warnings(reply: &Value) -> impl Iterator<Item = &str> {
    let preview = reply.get("preview_not_saved").and_then(Value::as_str);
    reply["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(move |w| Some(*w) != preview)
}

/// Report Save All, and say what each saved design's reply warned of, as a single Save does, with
/// the design's name. A failed save stays on the status line.
fn report_save_all(
    app: &mut SolveApp,
    saved: &[(String, Value)],
    saved_paths: &[String],
    skipped: &[SaveAllSkippedEntry],
    errors: &[(String, String)],
    cancelled_count: usize,
) {
    if errors.is_empty() {
        report_save_all_status(app, saved_paths, skipped, errors, cancelled_count);
    }
    // Every print-face notice first, so that none takes the status line from a warning.
    for (name, reply) in saved {
        if let Some(bodies) = crate::print_face_ui::left_out_names(app, reply) {
            let text = tr!(app, "ui.print_faces_not_saved", bodies = &bodies);
            app.set_localized_status(format!("{name}: {text}"), false);
        }
    }
    for (name, reply) in saved {
        for warning in save_warnings(reply) {
            app.set_localized_status(format!("{name}: {}", crate::i18n::tr_diagnostic(warning)), true);
        }
    }
    if !errors.is_empty() {
        report_save_all_status(app, saved_paths, skipped, errors, cancelled_count);
    }
}
fn collect_save_all_targets(app: &mut SolveApp) -> (Vec<SaveAllTarget>, Vec<SaveAllSkippedEntry>) {
    prune_all_draining_saves(app);
    let refreshing_assembly = app.edit_in_place.refreshing_assembly_path().map(str::to_owned);
    let (pending_uids, pending_paths) = pending_save_uids_and_paths(app);
    let prefs_keep_print_faces = app.preferences.keep_print_faces;
    let mut seen_paths = Vec::new();
    let mut targets = Vec::new();
    let mut skipped = Vec::new();
    // (an OK is held in its dialog, which goes on only where its tab is shown: the file would lack it)
    let slots = app.docs.background_slots();
    let held: Vec<u64> = slots.filter(|slot| crate::documents::slot_pending(app, slot)).map(|slot| slot.session.uid).collect();

    crate::documents::for_each_session_mut(app, |_, _, session| {
        if session.is_dirty() {
            session.recheck_read_only();
        }

        if held.contains(&session.uid) {
            skipped.push(SaveAllSkippedEntry { reason: "ok_held" });
            return;
        }
        let refreshing =
            refreshing_assembly.as_deref().is_some_and(|asm| session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, asm)));
        let host_busy = pending_uids.contains(&session.uid)
            || session.path.as_deref().is_some_and(|p| pending_paths.iter().any(|busy| crate::documents::same_path(busy, p)));
        let Some(eligibility) = classify_save_all_tab(session, refreshing, host_busy, &seen_paths) else {
            return;
        };
        match eligibility {
            Err(reason) => {
                skipped.push(SaveAllSkippedEntry { reason });
            }
            Ok(()) => {
                if let Some(p) = session.path.clone() {
                    seen_paths.push(p);
                }
                session.keep_print_faces = prefs_keep_print_faces;
                let mut copy = session.scratch();
                copy.path.clone_from(&session.path);
                copy.signing_allowed = true;
                targets.push(SaveAllTarget {
                    uid: session.uid,
                    document_id: session.document_id.clone(),
                    previous_path: session.path.clone(),
                    name: session.doc.name.clone(),
                    copy,
                });
            }
        }
    });

    (targets, skipped)
}

fn adopt_saved_metadata(app: &mut SolveApp, uid: u64, document_id: &str, previous_path: Option<String>) -> Option<String> {
    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let label = crate::agent_label::name_in(language, "file.save");
    let echo = tr!(language, "ui.command_done", command = &label);
    let (is_active, path, disk) = {
        let (is_active, owner) = crate::documents::session_by_uid_mut(app, uid, document_id)?;
        owner.echo(echo);
        (is_active, owner.path.clone(), owner.disk)
    };
    if is_active {
        crate::history_folds::remember(app);
    }
    if let Some(path_str) = path.as_deref() {
        app.home.add_recent(path_str);
    }
    let owner = if app.session.uid == uid && app.session.document_id == document_id {
        Some(&app.session)
    } else {
        app.docs.background().find(|session| session.uid == uid && session.document_id == document_id)
    };
    if let Some(owner) = owner {
        crate::home::remember_session(&mut app.home, owner);
    }
    crate::control::post_design_saved_for(app, document_id, path.clone(), disk, previous_path);
    path
}

fn finish_save_all(app: &mut SolveApp, outcomes: Vec<SaveAllOutcome>, skipped: Vec<SaveAllSkippedEntry>) {
    let mut saved_paths = Vec::new();
    let mut replies = Vec::new();
    let mut errors = Vec::new();
    let mut cancelled_count = 0usize;
    for item in outcomes {
        match item.result {
            Ok(reply) => {
                // The save may rename the design (a default name takes the file's).
                replies.push((item.copy.doc.name.clone(), reply));
                if let Some((_, owner)) = crate::documents::session_by_uid_mut(app, item.uid, &item.document_id) {
                    owner.adopt_save(&item.copy);
                }
                if let Some(path) = adopt_saved_metadata(app, item.uid, &item.document_id, item.previous_path) {
                    saved_paths.push(path);
                }
                crate::also_export::after_save(app, item.copy, None);
            }
            Err(_) if item.cancelled => cancelled_count += 1,
            Err(e) => errors.push((item.name, e)),
        }
    }
    let op_outcome = if let Some((_, first_err)) = errors.first() {
        crate::operations::Outcome::Failed(crate::friendly_error("file.save", first_err))
    } else if cancelled_count > 0 && saved_paths.is_empty() {
        crate::operations::Outcome::Cancelled
    } else {
        crate::operations::Outcome::Done
    };
    crate::operations::ended(app, "save:file.save_all", op_outcome);
    report_save_all(app, &replies, &saved_paths, &skipped, &errors, cancelled_count);
}

fn start_all_host(app: &mut SolveApp, targets: Vec<SaveAllTarget>, mut skipped: Vec<SaveAllSkippedEntry>, params: &Value) -> bool {
    let mut started = 0usize;
    let mut errors = Vec::new();
    for mut target in targets {
        let Some(persist) = app.services.persist_design.as_ref() else { break };
        let original_path = target.copy.path.clone();
        let original_name = target.copy.doc.name.clone();
        let original_revision = target.copy.revision;
        let mut params = params.clone();
        window_defaults(&mut params, &target.copy, app.preferences.saved_model_compression.level());
        match target.copy.prepare_host_save("file.save", &params) {
            Ok((value, bytes)) => {
                let Some(path) = target.copy.path.clone() else {
                    errors.push((target.name, "no path for the prepared save".to_string()));
                    continue;
                };
                if host_path_pending(app, &path) {
                    skipped.push(SaveAllSkippedEntry { reason: "busy" });
                    continue;
                }
                let done = persist(path, bytes);
                app.host_saves.push(HostSaving {
                    command: "file.save",
                    done,
                    copy: target.copy,
                    original_path,
                    original_name,
                    original_revision,
                    value,
                    reply: None,
                    check: None,
                });
                started += 1;
            }
            Err(e) => errors.push((target.name, e.to_string())),
        }
    }
    if started == 0 {
        report_save_all_status(app, &[], &skipped, &errors, 0);
    } else if let Some((_, first_error)) = errors.first() {
        let friendly = crate::friendly_error("file.save", first_error);
        app.set_localized_status(tr!(app, "ui.save_all_failed", failed = &errors.len().to_string(), error = &friendly), true);
    }
    started > 0
}

/// Land the releases still computing for designs behind the shown one, before all are saved. One
/// outside the folders of the agent asking, which its save skips, goes on computing. Returns why
/// the first one refused was, to say with [`say_unlanded`].
#[must_use]
pub(crate) fn land_behind(app: &mut SolveApp) -> Option<String> {
    let refused: Vec<_> = app
        .docs
        .background_mut()
        .filter(|slot| solidcraft_engine::save_all_skip_reason(&slot.session) != Some("outside_allowed_paths"))
        .filter_map(|slot| crate::joint_drag::land_behind(slot).err())
        .collect();
    refused.into_iter().next()
}

/// Say that a release behind another tab was refused, after a save's own message, which would
/// take the status line from it.
pub(crate) fn say_unlanded(app: &mut SolveApp, refused: Option<String>) {
    if let Some(e) = refused {
        app.set_status(crate::friendly_error("joint.reach", &e), true);
    }
}

/// Save every open tab (active + background) that has unsaved changes and a writable file path,
/// without opening Save As prompts for untitled tabs or overwriting read-only or conflicting files.
/// Returns true while asynchronous writes are under way.
pub fn start_all(app: &mut SolveApp) -> bool {
    if app.file_picker_busy() || app.file_load_holds() || app.docs.save_prompt_busy() {
        return false;
    }
    crate::joint_drag::land(app);
    let unlanded = land_behind(app);
    let mut params = crate::toolbar::provenance_params(app);
    crate::also_export::not_in_the_save(&mut params);
    // Each design takes its own level (#39412), so the defaults are added per target.
    let preferred = app.preferences.saved_model_compression.level();
    let (targets, skipped) = collect_save_all_targets(app);
    if targets.is_empty() {
        report_save_all_status(app, &[], &skipped, &[], 0);
        say_unlanded(app, unlanded);
        return false;
    }
    if app.services.persist_design.is_some() {
        let started = start_all_host(app, targets, skipped, &params);
        say_unlanded(app, unlanded);
        return started;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        let given = params.clone();
        let job = solidcraft_engine::kernel::kernel_thread("save").spawn(move || {
            let mut outcomes = Vec::with_capacity(targets.len());
            for mut target in targets {
                watching.next_save();
                if watching.is_cancelled() {
                    outcomes.push(SaveAllOutcome {
                        uid: target.uid,
                        document_id: target.document_id,
                        previous_path: target.previous_path,
                        name: target.name,
                        copy: target.copy,
                        result: Err("save cancelled".into()),
                        cancelled: true,
                    });
                    continue;
                }
                let mut each = given.clone();
                window_defaults(&mut each, &target.copy, preferred);
                let r = solidcraft_engine::doc::progress::watch(watching.clone(), || target.copy.execute("file.save", &each));
                let cancelled = matches!(&r, Err(solidcraft_engine::EngineError::Cancelled(_)));
                outcomes.push(SaveAllOutcome {
                    uid: target.uid,
                    document_id: target.document_id,
                    previous_path: target.previous_path,
                    name: target.name,
                    copy: target.copy,
                    result: r.map_err(|e| e.to_string()),
                    cancelled,
                });
            }
            let _ = tx.send(outcomes);
        });
        if job.is_ok() {
            app.saving = Some(Saving {
                command: "file.save_all",
                done: SaveDone::All { done: rx, skipped, unlanded },
                progress,
                request: None,
                save_as: None,
            });
            return true;
        }
        false
    }
    #[cfg(target_arch = "wasm32")]
    {
        let mut saved_paths = Vec::new();
        let mut errors = Vec::new();
        for mut target in targets {
            let mut each = params.clone();
            window_defaults(&mut each, &target.copy, preferred);
            match target.copy.execute("file.save", &each) {
                Ok(_) => {
                    if let Some((_, owner)) = crate::documents::session_by_uid_mut(app, target.uid, &target.document_id) {
                        owner.adopt_save(&target.copy);
                    }
                    if let Some(path) = adopt_saved_metadata(app, target.uid, &target.document_id, target.previous_path) {
                        saved_paths.push(path);
                    }
                }
                Err(e) => errors.push((target.name, e.to_string())),
            }
        }
        report_save_all_status(app, &saved_paths, &skipped, &errors, 0);
        say_unlanded(app, unlanded);
        false
    }
}

/// Synchronous `file.save_all` for programmatic `SolveApp::run` / control API / MCP.
pub(crate) fn run_save_all(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    use solidcraft_engine::schema::save::{SaveAllParams, SaveAllResult, SaveAllSkipped, SaveResult};
    let p_obj = if p.is_null() { serde_json::json!({}) } else { p.clone() };
    if !p_obj.is_object() {
        return Err("invalid parameters for `file.save_all`: parameters must be a JSON object".into());
    }
    let SaveAllParams {} = serde_json::from_value(p_obj).map_err(|e| format!("invalid parameters for `file.save_all`: {e}"))?;
    if app.docs.save_prompt_busy() {
        return Err("finish the save prompt before saving all designs".into());
    }
    if app.agent_chat.following_document && !app.preferences.agent_shared_session {
        return Err("cannot save all design tabs during an assistant turn unless shared session across tabs is enabled".into());
    }
    if app.services.persist_design.is_some() {
        return Err("file.save_all cannot run synchronously with browser host storage".into());
    }
    prune_all_draining_saves(app);
    let unlanded = land_behind(app);
    let refreshing_assembly = app.edit_in_place.refreshing_assembly_path().map(str::to_owned);
    let (pending_uids, pending_paths) = pending_save_uids_and_paths(app);
    let keep_print_faces = app.preferences.keep_print_faces;
    let params = crate::toolbar::provenance_params(app);
    let language = solidcraft_ui_text::Locale::for_language(&app.preferences.language);
    let label = crate::agent_label::name_in(language, "file.save");
    let echo = tr!(language, "ui.command_done", command = &label);

    let mut seen_paths = Vec::new();
    let mut saved: Vec<SaveResult> = Vec::new();
    let mut skipped: Vec<SaveAllSkipped> = Vec::new();
    let mut skipped_entries: Vec<SaveAllSkippedEntry> = Vec::new();
    let mut saved_events: Vec<(String, Option<String>, Option<solidcraft_engine::io::design_lock::FileStamp>, Option<String>)> = Vec::new();
    let mut recent_paths: Vec<String> = Vec::new();
    let mut active_saved = false;
    let mut errors: Vec<(String, String)> = Vec::new();
    let mut replies: Vec<(String, Value)> = Vec::new();

    crate::documents::for_each_session_mut(app, |_, is_active, session| {
        let refreshing =
            refreshing_assembly.as_deref().is_some_and(|asm| session.path.as_deref().is_some_and(|p| crate::documents::same_path(p, asm)));
        let host_busy = pending_uids.contains(&session.uid)
            || session.path.as_deref().is_some_and(|p| pending_paths.iter().any(|busy| crate::documents::same_path(busy, p)));
        let Some(eligibility) = classify_save_all_tab(session, refreshing, host_busy, &seen_paths) else {
            return;
        };
        match eligibility {
            Err(reason) => {
                let path = session.path.clone().filter(|p| solidcraft_engine::io::vfs::check(p).is_ok());
                skipped_entries.push(SaveAllSkippedEntry { reason });
                skipped.push(SaveAllSkipped {
                    document_id: session.document_id.clone(),
                    name: session.doc.name.clone(),
                    path,
                    reason: reason.to_owned(),
                    error: None,
                });
            }
            Ok(()) => {
                if let Some(p) = session.path.clone() {
                    seen_paths.push(p);
                }
                session.keep_print_faces = keep_print_faces;
                let previous_path = session.path.clone();
                match session.execute("file.save", &params) {
                    Ok(v) => {
                        session.echo(echo.clone());
                        if is_active {
                            active_saved = true;
                        }
                        if let Some(path) = session.path.clone() {
                            recent_paths.push(path);
                        }
                        saved_events.push((session.document_id.clone(), session.path.clone(), session.disk, previous_path));
                        replies.push((session.doc.name.clone(), v.clone()));
                        if let Ok(res) = serde_json::from_value::<SaveResult>(v) {
                            saved.push(res);
                        }
                    }
                    Err(e) => {
                        errors.push((session.doc.name.clone(), e.to_string()));
                        let (reason, error) = solidcraft_engine::save_all_failure(&e);
                        let path = session.path.clone().filter(|p| solidcraft_engine::io::vfs::check(p).is_ok());
                        skipped.push(SaveAllSkipped {
                            document_id: session.document_id.clone(),
                            name: session.doc.name.clone(),
                            path,
                            reason,
                            error,
                        });
                    }
                }
            }
        }
    });

    if active_saved {
        crate::history_folds::remember(app);
    }
    for path in &recent_paths {
        app.home.add_recent(path);
    }
    let saved_ids: Vec<String> = saved_events.iter().map(|(id, ..)| id.clone()).collect();
    for id in &saved_ids {
        if app.session.document_id == *id {
            crate::home::remember_session(&mut app.home, &app.session);
        } else if let Some(slot) = app.docs.background().find(|s| s.document_id == *id) {
            crate::home::remember_session(&mut app.home, slot);
        }
    }
    for (doc_id, path, disk, previous) in saved_events {
        crate::control::post_design_saved_for(app, &doc_id, path, disk, previous);
    }
    let saved_paths: Vec<String> = saved.iter().map(|s| s.path.clone()).collect();
    report_save_all(app, &replies, &saved_paths, &skipped_entries, &errors, 0);
    say_unlanded(app, unlanded);
    let result = SaveAllResult { saved_count: saved.len(), skipped_count: skipped.len(), saved, skipped, param_warnings: Vec::new() };
    serde_json::to_value(result).map_err(|e| format!("file.save_all: {e}"))
}

/// The refusal a plain-JSON save of this design gets, with the path it was going to.
fn json_refused(app: &SolveApp, params: &Value) -> Option<String> {
    // Host preparation checks the writer's copy with its drawings embedded.
    if app.services.persist_design.is_some() {
        return None;
    }
    let path = params.get("path").and_then(Value::as_str).filter(|path| !path.trim().is_empty()).or(app.session.path.as_deref())?;
    let json = match params.get("format").and_then(Value::as_str) {
        Some(format) => format == "json",
        None => std::path::Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json")),
    };
    if !json {
        return None;
    }
    app.session.json_save_refusal(path).map(|why| format!("{path}: {why}"))
}

/// The window's Save As to `path` ended, with `error` when it failed. The host's file dialogs are
/// told: only a folder that took the file is remembered (#36253). Returns the folder to try when
/// the chosen one can't take the file.
pub(crate) fn save_as_ended(app: &SolveApp, path: &str, error: Option<&str>) -> Option<String> {
    let try_folder = error.and_then(|error| folder_to_try(app, path, error));
    let end = match (error, &try_folder) {
        (None, _) => SaveAsEnd::Written(path.to_owned()),
        (Some(_), Some(folder)) => SaveAsEnd::Refused { try_folder: folder.clone() },
        (Some(_), None) => return None,
    };
    if let Some(ended) = &app.services.save_as_ended {
        ended(end);
    }
    try_folder
}

/// The folder to suggest when a save to `path` failed because of its folder: no permission to
/// write there, or no such folder. The Designs folder of Preferences, else the home folder. None
/// for any other failure (a full disk), which another folder may not cure.
fn folder_to_try(app: &SolveApp, path: &str, error: &str) -> Option<String> {
    let refused = std::path::Path::new(path).parent()?;
    if !error.contains(solidcraft_engine::io::safe_write::WRITE_DENIED) && refused.is_dir() {
        return None;
    }
    let designs = std::path::PathBuf::from(app.preferences.designs_folder.trim());
    first_other_folder(refused, [Some(designs), crate::home::home_folder()])
}

/// The first of `folders` that exists and is not `refused`.
fn first_other_folder(refused: &std::path::Path, folders: [Option<std::path::PathBuf>; 2]) -> Option<String> {
    let found = folders.into_iter().flatten().find(|f| f.is_absolute() && f.as_path() != refused && f.is_dir())?;
    Some(found.to_string_lossy().into_owned())
}

/// Show a failed save's message with the folder to try instead.
pub(crate) fn say_try_folder(app: &mut SolveApp, error: &str, folder: &str) {
    let error = crate::i18n::tr_diagnostic(error);
    let text = tr!(app, "ui.save_try_folder", error = &error, folder = folder);
    app.set_localized_status(text, true);
}

fn finish_result(app: &mut SolveApp, command: &str, result: &Result<Value, String>, try_folder: Option<&str>) {
    app.finish_save(command, result, try_folder);
    offer_container(app, result);
    show_warning(app, result);
}

/// Show the save's first warning as an error. An incomplete link check is not one: the save
/// already said it as a Design links notice. Nor are display meshes left out
/// ([`save_warnings`]). Print faces the file left out (#30189) are said
/// first, and on the status line only in place of the plain "Saved" status: a signed or
/// earlier-signature save, a Design links notice and "saved earlier" keep it, as does a warning
/// said after it.
pub(crate) fn show_warning(app: &mut SolveApp, result: &Result<Value, String>) {
    let Ok(v) = result else { return };
    if let Some(bodies) = crate::print_face_ui::left_out_names(app, v) {
        let text = tr!(app, "ui.print_faces_not_saved", bodies = &bodies);
        let plain = v.get("path").and_then(Value::as_str).map(|path| tr!(app, "ui.design_saved", path = crate::display_user_path(path)));
        let show = match &app.status {
            None => true,
            Some((shown, _, error)) => !error && plain.as_deref() == Some(shown.as_str()),
        };
        crate::print_face_ui::say_left_out(app, text, show);
    }
    let links = v.get("link_warning").and_then(Value::as_str);
    if let Some(first) = save_warnings(v).find(|w| Some(*w) != links) {
        app.set_status(first, true);
    }
}

#[cfg(test)]
mod tests {
    // Only the `#[cfg(unix)]` tests translate a string.
    #[cfg(unix)]
    use crate::tr;
    use serde_json::{Value, json};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc::{Receiver, Sender};

    type HostWrite = (String, Vec<u8>, std::sync::mpsc::Sender<Result<(), String>>);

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

    /// A template saved as `.scdwgt` names the file, and a design's name in the wait for an
    /// assembly's links is its name: neither is an engine sentence, so both stay as they are in German.
    #[cfg(unix)]
    #[test]
    fn rt_german_template_saved_as_scdwgt_keeps_a_stitch_diagnostic_file_name() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("de");
        let sentence = "Stitch result `A` remains open (boundary edges: 2).";
        let stitch = crate::i18n::tr_diagnostic(sentence);
        assert_ne!(stitch, sentence);
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "de".into();
        let file = format!("{sentence}scdwgt");
        let path = h.dir.join(&file).to_string_lossy().into_owned();
        h.app.finish_command("drawing.template.save", &Ok(json!({"path": path, "renamed_from": "t.json"})));
        let status = said(&h.app);
        let language = solidcraft_ui_text::Locale::for_language("de");
        assert_eq!(status, tr!(language, "drawing.template_saved_as_scdwgt", name = &file));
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
        h.app.saving = Some(super::Saving::single("file.save", save_done, Default::default()));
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

    /// #19988: the window's saves compress the saved model as "Saved model compression" says, a
    /// `cache_level` given to the save wins over it, and no save says anything about compression.
    #[test]
    fn window_saves_compress_the_saved_model_as_the_preference_says() {
        use crate::prefs::SavedModelCompression as Compression;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for i in 0..12 {
            h.app.run("solid.box", json!({"length": 10 + i, "width": 20, "height": 5, "corner": [40 * i, 0, 0], "operation": "new"})).unwrap();
        }
        h.frames(2);
        let saved = |h: &mut crate::scenario::Harness, name: &str, choice: Compression, extra: Value| {
            h.app.preferences.saved_model_compression = choice;
            let path = h.dir.join(name);
            let mut params = json!({"path": path.to_string_lossy()});
            if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
                params.extend(extra.clone());
            }
            super::start(&mut h.app, "file.save_as", params);
            super::tick(&mut h.app, true);
            let said = h.app.status.as_ref().map(|status| status.0.to_lowercase()).unwrap_or_default();
            assert!(!said.contains("compress") && !said.contains("level"), "{said}");
            assert!(h.app.dialog.is_none(), "a save asks nothing");
            std::fs::metadata(&path).unwrap().len()
        };
        let fastest = saved(&mut h, "Part a.sc", Compression::Fastest, json!({}));
        let balanced = saved(&mut h, "Part b.sc", Compression::Balanced, json!({}));
        let smallest = saved(&mut h, "Part c.sc", Compression::Smallest, json!({}));
        assert!(fastest > balanced && balanced >= smallest, "{fastest} {balanced} {smallest}");
        let asked = saved(&mut h, "Part d.sc", Compression::Smallest, json!({"cache_level": 1}));
        assert!(asked > balanced, "the save's own level wins: {asked} against {balanced}");
        // A design with a level of its own keeps it whatever the preference says, and a save
        // that names a level still wins.
        h.app.run("document.metadata.set", json!({"key": "cache_level", "value": 1})).unwrap();
        let own = saved(&mut h, "Part e.sc", Compression::Smallest, json!({}));
        assert!(own > balanced, "the design's own level, not the preference: {own} against {balanced}");
        let over = saved(&mut h, "Part f.sc", Compression::Fastest, json!({"cache_level": 9}));
        assert!(over < own, "the save's own level wins over the design's: {over} against {own}");
    }

    /// #39412: Save All compresses the saved model as Save does.
    #[test]
    fn save_all_compresses_the_saved_model_as_the_preference_says() {
        use crate::prefs::SavedModelCompression as Compression;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for i in 0..12 {
            h.app.run("solid.box", json!({"length": 10 + i, "width": 20, "height": 5, "corner": [40 * i, 0, 0], "operation": "new"})).unwrap();
        }
        h.frames(2);
        let path = h.dir.join("Part.sc");
        h.app.session.execute("file.save_as", &json!({"path": path.to_string_lossy()})).unwrap();
        // A property of the same length each time dirties the design and leaves its model alone.
        let mut all = |choice: Compression, note: &str| {
            h.app.preferences.saved_model_compression = choice;
            h.app.run("document.metadata.set", json!({"key": "description", "value": note})).unwrap();
            h.frames(2);
            assert!(super::start_all(&mut h.app), "a save is under way");
            super::tick(&mut h.app, true);
            assert!(!h.app.session.is_dirty(), "saved");
            std::fs::metadata(&path).unwrap().len()
        };
        let smallest = all(Compression::Smallest, "one");
        let fastest = all(Compression::Fastest, "two");
        // By more than a letter of the property could make.
        assert!(fastest > smallest + 100, "{fastest} against {smallest}");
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
        h.app.saving = Some(super::Saving::single("file.save_as", done, Default::default()));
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
        h.app.saving = Some(super::Saving::single("file.save_as", done, Default::default()));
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
        h.app.saving = Some(super::Saving::single("file.save_as", done, progress.clone()));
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

    #[test]
    fn a_portal_save_in_commit_cannot_be_cancelled_from_the_operations_panel() {
        let mut h = crate::scenario::Harness::new();
        let (_finish, done) = std::sync::mpsc::channel();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        h.app.saving = Some(super::Saving::single("file.save_as", done, progress.clone()));
        solidcraft_engine::doc::progress::watch(progress.clone(), || {
            assert!(solidcraft_engine::kernel::watch::current().unwrap().begin_commit());
        });

        let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
        assert_eq!(listed["operations"][0]["cancellable"], false, "{listed}");
        assert!(crate::operations::control(&mut h.app, &json!({"cancel": "save:file.save_as"})).is_err());
        assert!(!progress.is_cancelled());
    }

    /// A design holding binary data (here a plugin's file) can't be a plain JSON design: Save As
    /// .json is refused, writes nothing, keeps the design unsaved, and its toast offers Save as .sc.
    /// It is refused before a save starts, so no save worker can hold the window (#28675).
    #[test]
    fn a_json_save_of_binary_data_is_refused_and_offers_a_container() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.session.doc_mut().plugin_data.insert("gears/blobs/table.bin".into(), vec![0, 1, 2, 255].into());
        let path = h.dir.join("Gears.json");
        assert!(!super::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()})), "no save started");
        assert!(h.app.saving.is_none() && !h.app.file_picker_busy(), "the window is not held");
        super::tick(&mut h.app, true);
        assert!(!path.exists() && h.app.session.is_dirty(), "nothing written, nothing lost");
        let (text, _, error) = h.app.status.clone().unwrap();
        assert!(error && text.contains("plugin files"), "{text}");
        h.frame();
        // The button as the toast shows it.
        let offered = |h: &mut crate::scenario::Harness| {
            let modules = h.call("ui.describe", json!({}))["result"]["modules"].as_array().unwrap().clone();
            modules.iter().find(|m| m["role"] == "notices").unwrap().to_string().contains("document.save_as_sc")
        };
        assert!(offered(&mut h), "the toast offers Save as .sc");
        // #39411: another design in front, with the message still shown, is not offered it.
        let shown = h.app.session.uid;
        h.app.run("file.new", json!({"new_tab": true})).unwrap();
        h.frame();
        assert!(h.app.status_save_sc, "the message is still the one shown");
        assert!(h.app.session.uid != shown && !offered(&mut h), "not for the other design");
        h.app.run("view.previous_tab", json!({})).unwrap();
        h.frame();
        assert_eq!(h.app.session.uid, shown);
        assert!(offered(&mut h), "offered again in front of its own design");
        // Any other message takes the offer away.
        h.app.set_status("Saved", false);
        assert!(!h.app.status_save_sc);
    }

    /// Save As, with the dialog answering `path`, until the save has ended.
    fn save_as_to(h: &mut crate::scenario::Harness, path: &std::path::Path) {
        let chosen = path.to_string_lossy().into_owned();
        h.app.services.pick_save = Some(Box::new(move |_, _| Box::pin(std::future::ready(Some(chosen.clone())))));
        crate::toolbar::save_as_named(&mut h.app, "Part", "sc");
        crate::file_picker::tick(&mut h.app, &h.ctx);
        super::tick(&mut h.app, true);
        assert!(!h.app.file_picker_busy(), "the save has ended");
    }

    /// #36253: a Save As its folder can't take names a folder to try, writes nothing there itself
    /// and leaves the design unsaved. The chosen "folder" is a file, which no system saves into.
    #[test]
    fn a_save_as_its_folder_refuses_names_a_folder_to_try() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let designs = h.dir.join("Designs");
        std::fs::create_dir_all(&designs).unwrap();
        h.app.preferences.designs_folder = designs.to_string_lossy().into_owned();
        let not_a_folder = h.dir.join("notes.txt");
        std::fs::write(&not_a_folder, "notes").unwrap();

        save_as_to(&mut h, &not_a_folder.join("Part.sc"));
        let (text, _, error) = h.app.status.clone().unwrap();
        assert!(error && text.contains("notes.txt"), "the message still names the file: {text}");
        assert!(text.contains(&*designs.to_string_lossy()), "and a folder to try: {text}");
        assert!(h.app.session.is_dirty() && h.app.session.path.is_none(), "the design is still unsaved");
        assert_eq!(std::fs::read_dir(&designs).unwrap().count(), 0, "nothing is saved there unasked");

        // A save that works says where it went and suggests nothing.
        let saved = h.dir.join("Part.sc");
        save_as_to(&mut h, &saved);
        let (text, _, error) = h.app.status.clone().unwrap();
        assert!(!error && saved.is_file(), "{text}");
        assert!(!text.contains(&*designs.to_string_lossy()), "{text}");
    }

    /// #36253: the host's file dialogs hear of a Save As once it has ended: the path when it was
    /// written, the folder to try when its folder refused it, nothing for any other failure.
    #[test]
    fn the_file_dialogs_are_told_how_a_save_as_ended() {
        use super::SaveAsEnd;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let designs = h.dir.join("Designs");
        std::fs::create_dir_all(&designs).unwrap();
        let designs = designs.to_string_lossy().into_owned();
        h.app.preferences.designs_folder.clone_from(&designs);
        let told = Rc::new(RefCell::new(Vec::new()));
        let heard = told.clone();
        h.app.services.save_as_ended = Some(Box::new(move |end| heard.borrow_mut().push(end)));

        let not_a_folder = h.dir.join("notes.txt");
        std::fs::write(&not_a_folder, "notes").unwrap();
        save_as_to(&mut h, &not_a_folder.join("Part.sc"));
        let saved = h.dir.join("Part.sc");
        save_as_to(&mut h, &saved);
        let written = SaveAsEnd::Written(saved.to_string_lossy().into_owned());
        assert_eq!(*told.borrow(), [SaveAsEnd::Refused { try_folder: designs.clone() }, written]);

        // No permission is the folder's refusal; a full disk is not.
        let path = saved.to_string_lossy().into_owned();
        let denied = format!("can't write {path}: {}", solidcraft_engine::io::safe_write::WRITE_DENIED);
        assert_eq!(super::save_as_ended(&h.app, &path, Some(&denied)), Some(designs));
        told.borrow_mut().clear();
        assert_eq!(super::save_as_ended(&h.app, &path, Some("no space left on device")), None);
        assert!(told.borrow().is_empty());
    }

    /// The folder that refused the save is never the one suggested, nor is one that isn't there.
    #[test]
    fn the_folder_to_try_exists_and_is_not_the_one_that_refused() {
        let h = crate::scenario::Harness::new();
        let (first, second) = (h.dir.join("First"), h.dir.join("Second"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let name = |f: &std::path::Path| Some(f.to_string_lossy().into_owned());
        let try_first = |refused: &std::path::Path| super::first_other_folder(refused, [Some(first.clone()), Some(second.clone())]);
        assert_eq!(try_first(&h.dir), name(&first));
        assert_eq!(try_first(&first), name(&second));
        let unusable = [Some(std::path::PathBuf::new()), Some(h.dir.join("Gone"))];
        assert_eq!(super::first_other_folder(&h.dir, unusable), None);
    }

    #[test]
    fn json_save_keeps_separate_drawing_images_and_refuses_embedded_ones() {
        let mut h = crate::scenario::Harness::new();
        let path = h.dir.join("Drawing.json");
        let drawing_path = h.dir.join("Sheet.scdwg");
        let image_path = h.dir.join("Logo.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255])).save(&image_path).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("file.save_as", json!({"path": path})).unwrap();
        h.app.run("drawing.create", json!({})).unwrap();
        let sheet = solidcraft_engine::doc::ids::encode(h.app.session.drawing("test").unwrap().sheets[0].id);
        h.app.run("drawing.image.add", json!({"sheet": sheet, "file": image_path, "rect_mm": [10, 20, 30, 40]})).unwrap();

        // Embedded image bytes cannot go in JSON; the saved design stays intact.
        let before = std::fs::read(&path).unwrap();
        assert!(!super::start(&mut h.app, "file.save", json!({})));
        assert!(h.app.saving.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(h.app.session.is_dirty());

        h.app.run("drawing.save_file", json!({"path": drawing_path})).unwrap();
        // Remove the existing drawing file so Save must actually write it again.
        std::fs::rename(&drawing_path, h.dir.join("Previous.scdwg")).unwrap();
        assert!(super::json_refused(&h.app, &json!({})).is_none());
        assert!(super::start(&mut h.app, "file.save", json!({})));
        super::tick(&mut h.app, true);
        assert!(h.app.saving.is_none());
        assert!(!h.app.session.is_dirty(), "{:?}", h.app.status);
        let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(saved["drawings"].as_array().is_none_or(|d| d.is_empty()));
        assert!(drawing_path.exists());
        assert!(!std::fs::read(&drawing_path).unwrap().is_empty());

        // Host saves keep the drawing embedded, even with a separate native file.
        let writes = browser_writes(&mut h.app);
        assert!(!super::start(&mut h.app, "file.save", json!({})));
        assert!(writes.borrow().is_empty());
        assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.contains("drawing images")));
    }

    #[test]
    fn json_refusal_follows_the_save_path_and_explicit_format() {
        let mut h = crate::scenario::Harness::new();
        h.app.session.doc_mut().plugin_data.insert("gears/blobs/table.bin".into(), vec![1].into());
        h.app.session.path = Some(h.dir.join("Gears.JSON").to_string_lossy().into_owned());
        for params in [json!({}), json!({"path": ""}), json!({"path": "  "}), json!({"path": "Gears.sc", "format": "json"})] {
            assert!(super::json_refused(&h.app, &params).is_some(), "{params}");
            assert!(!super::start(&mut h.app, "file.save", params));
            assert!(h.app.saving.is_none());
            assert!(h.app.status_save_sc);
        }
        // An explicit container format wins even when the path ends in .json.
        assert!(super::json_refused(&h.app, &json!({"format": "container"})).is_none());
        assert!(super::json_refused(&h.app, &json!({"path": "Gears.sc"})).is_none());
        h.app.session.doc_mut().plugin_data.clear();
        assert!(super::json_refused(&h.app, &json!({})).is_none());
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
        crate::toolbar::exported(&mut h.app, "/downloads/Flute key.step", &json!({}), false);
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Exported Flute key.step", false)));
        crate::toolbar::exported(&mut h.app, r"D:\Downloads\Flute key.step", &json!({}), false);
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some((r"Exported D:\Downloads\Flute key.step", false)));
    }

    #[test]
    fn save_all_saves_multiple_dirty_tabs_and_preserves_active_tab() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("save_all must not open a Save As picker")));

        // Tab 0: saved, then modified.
        let path_a = h.dir.join("tab_a.sc");
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("file.save_as", json!({"path": path_a.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        assert!(h.app.session.is_dirty());

        // Tab 1: saved, then modified.
        crate::documents::new_tab(&mut h.app);
        let path_b = h.dir.join("tab_b.sc");
        h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5})).unwrap();
        h.app.run("file.save_as", json!({"path": path_b.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 6})).unwrap();
        assert!(h.app.session.is_dirty());

        // Tab 2: saved, then modified; switch back to Tab 1 so both active and background tabs are dirty.
        crate::documents::new_tab(&mut h.app);
        let path_c = h.dir.join("tab_c.sc");
        h.app.run("solid.box", json!({"length": 30, "width": 10, "height": 5})).unwrap();
        h.app.run("file.save_as", json!({"path": path_c.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 8})).unwrap();
        crate::documents::switch(&mut h.app, 1);
        let active_uid = h.app.session.uid;
        assert_eq!(h.app.docs.active, 1);

        assert!(super::start_all(&mut h.app));
        super::tick(&mut h.app, true);
        assert!(h.app.saving.is_none());
        assert_eq!(h.app.docs.active, 1, "active tab index is preserved");
        assert_eq!(h.app.session.uid, active_uid, "active tab session is preserved");

        let sessions = crate::documents::open_sessions(&h.app);
        assert_eq!(sessions.len(), 3);
        for (idx, path) in [(0, &path_a), (1, &path_b), (2, &path_c)] {
            assert!(!sessions[idx].is_dirty(), "tab {idx} should be clean after save_all");
            assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap().features.len(), 2);
        }
        let (status, _, is_error) = h.app.status.as_ref().expect("status set");
        assert!(!is_error);
        assert!(status.contains("3"), "{status}");
    }

    #[test]
    fn save_all_skips_clean_untitled_read_only_and_disk_changed_tabs_without_prompts() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("save_all must not open a Save As picker")));

        // Tab 0: dirty + writable path (should save).
        let path_ok = h.dir.join("writable.sc");
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("file.save_as", json!({"path": path_ok.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();

        // Tab 1: clean saved tab (ignored silently, not rewritten or skipped).
        crate::documents::new_tab(&mut h.app);
        let path_clean = h.dir.join("clean.sc");
        h.app.run("solid.box", json!({"length": 12, "width": 12, "height": 12})).unwrap();
        h.app.run("file.save_as", json!({"path": path_clean.to_string_lossy()})).unwrap();
        let clean_bytes_before = std::fs::read(&path_clean).unwrap();

        // Tab 2: dirty untitled tab (path: None -> skipped cleanly, stays dirty).
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.box", json!({"length": 8, "width": 8, "height": 8})).unwrap();
        assert!(h.app.session.path.is_none() && h.app.session.is_dirty());

        // Tab 3: dirty read-only tab (skipped cleanly, file untouched, stays dirty).
        crate::documents::new_tab(&mut h.app);
        let path_ro = h.dir.join("readonly.sc");
        h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 6})).unwrap();
        h.app.run("file.save_as", json!({"path": path_ro.to_string_lossy()})).unwrap();
        let ro_bytes_before = std::fs::read(&path_ro).unwrap();
        h.app.session.read_only = true;
        h.app.run("solid.sphere", json!({"diameter": 2})).unwrap();

        // Tab 4: dirty tab whose file changed on disk (skipped cleanly, no silent overwrite, no modal prompt).
        crate::documents::new_tab(&mut h.app);
        let path_conflict = h.dir.join("conflict.sc");
        h.app.run("solid.box", json!({"length": 15, "width": 15, "height": 15})).unwrap();
        h.app.run("file.save_as", json!({"path": path_conflict.to_string_lossy()})).unwrap();
        let mut external = solidcraft_engine::Session::default();
        external.execute("doc.open", &json!({"path": path_conflict.to_string_lossy()})).unwrap();
        external.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "operation": "new"})).unwrap();
        external.execute("file.save_as", &json!({"path": path_conflict.to_string_lossy()})).unwrap();
        let conflict_bytes_external = std::fs::read(&path_conflict).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 9})).unwrap();
        assert!(h.app.session.disk_changed());

        // Switch active tab to Tab 2 (untitled) and run Save All.
        crate::documents::switch(&mut h.app, 2);
        let active_uid = h.app.session.uid;

        assert!(super::start_all(&mut h.app));
        super::tick(&mut h.app, true);

        assert!(!h.app.file_picker_busy() && !h.app.disk_prompt && h.app.file_picker.is_none());
        assert_eq!(h.app.docs.active, 2);
        assert_eq!(h.app.session.uid, active_uid);

        let sessions = crate::documents::open_sessions(&h.app);
        assert!(!sessions[0].is_dirty(), "writable dirty tab was saved");
        assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&path_ok).unwrap()).unwrap().features.len(), 2);
        assert!(!sessions[1].is_dirty(), "clean tab stays clean");
        assert_eq!(std::fs::read(&path_clean).unwrap(), clean_bytes_before);
        assert!(sessions[2].is_dirty() && sessions[2].path.is_none(), "untitled tab skipped and remains dirty");
        assert!(sessions[3].is_dirty() && sessions[3].read_only, "read-only tab skipped and remains dirty");
        assert_eq!(std::fs::read(&path_ro).unwrap(), ro_bytes_before, "read-only file untouched");
        assert!(sessions[4].is_dirty(), "conflicting tab skipped and remains dirty");
        assert_eq!(std::fs::read(&path_conflict).unwrap(), conflict_bytes_external, "conflicting file not overwritten");

        let (status, _, is_error) = h.app.status.as_ref().expect("status set");
        assert!(!is_error);
        assert!(status.contains("1") && status.contains("3"), "{status}");
    }

    #[test]
    fn save_all_programmatic_command_and_browser_host_work_across_tabs() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path_a = h.dir.join("prog_a.sc");
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("file.save_as", json!({"path": path_a.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();

        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5})).unwrap();

        let reply = h.app.run("file.save_all", json!({})).unwrap();
        assert_eq!(reply["saved_count"], 1);
        assert_eq!(reply["skipped_count"], 1);
        assert_eq!(reply["skipped"][0]["reason"], "untitled");
        assert_eq!(h.app.docs.active, 1);
        assert!(!crate::documents::open_sessions(&h.app)[0].is_dirty());
        assert!(h.app.session.is_dirty());

        // Nothing dirty left with a path: UI start_all reports skipped without starting a worker.
        assert!(!super::start_all(&mut h.app));
        let (status, _, is_error) = h.app.status.as_ref().expect("status set");
        assert!(!is_error && status.contains("1"), "{status}");

        // Browser host persist_design path saves eligible background/active tabs asynchronously.
        let mut bh = crate::scenario::Harness::new();
        bh.app.home.open = false;
        let writes = browser_writes(&mut bh.app);
        bh.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let host_a = bh.dir.join("host_a.sc");
        assert!(super::start(&mut bh.app, "file.save_as", json!({"path": host_a.to_string_lossy()})));
        let (_, _, done) = writes.borrow_mut().pop().unwrap();
        done.send(Ok(())).unwrap();
        super::tick(&mut bh.app, false);
        bh.app.run("solid.sphere", json!({"diameter": 3})).unwrap();

        crate::documents::new_tab(&mut bh.app);
        bh.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4})).unwrap();
        assert!(super::start_all(&mut bh.app));
        assert_eq!(writes.borrow().len(), 1);
        let (sent_path, _, done) = writes.borrow_mut().pop().unwrap();
        assert_eq!(Some(sent_path.as_str()), host_a.to_str());
        done.send(Ok(())).unwrap();
        super::tick(&mut bh.app, false);
        assert!(!crate::documents::open_sessions(&bh.app)[0].is_dirty());
        assert!(bh.app.session.is_dirty(), "untitled active tab remains dirty");
    }

    /// An agent's Save All gives a design whose file another program writes during its save the reason
    /// it gives one changed before: `changed_on_disk`, with no `error`.
    #[test]
    fn a_programmatic_save_all_says_a_file_changed_during_its_save_as_one_changed_before() {
        /// The other program: writes the file when the save says it is writing its own.
        struct Meanwhile(std::path::PathBuf);
        impl solidcraft_engine::kernel::watch::Watch for Meanwhile {
            fn cancelled(&self) -> bool {
                false
            }
            fn progress(&self, stage: &'static str, _: usize, _: usize) {
                if stage == "writing" {
                    std::fs::write(&self.0, b"theirs").unwrap();
                }
            }
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let path = h.dir.join("changed.sc");
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("file.save_as", json!({"path": path.to_string_lossy()})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let watch = std::sync::Arc::new(Meanwhile(path.clone()));
        let reply = solidcraft_engine::kernel::watch::watching(watch, || h.app.run("file.save_all", json!({}))).unwrap();
        assert_eq!((&reply["skipped"][0]["reason"], &reply["skipped"][0]["error"]), (&json!("changed_on_disk"), &Value::Null), "{reply}");
        assert_eq!(std::fs::read(&path).unwrap(), b"theirs");
        assert!(h.app.session.is_dirty());
    }

    /// Save All says what each design's save warned of, naming the design, as Save does.
    #[test]
    fn save_all_says_each_designs_save_warnings_by_name() {
        for window in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
            h.app.run("file.save_as", json!({"path": h.dir.join("block.sc").to_string_lossy()})).unwrap();
            h.app.run("body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]})).unwrap();
            // A design whose opening was cancelled has no bodies to keep in the model cache, and
            // its save says so.
            crate::documents::new_tab(&mut h.app);
            h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 6})).unwrap();
            let stopped = h.dir.join("stopped.sc").to_string_lossy().to_string();
            h.app.run("file.save_as", json!({"path": stopped, "cache": false})).unwrap();
            let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
            progress.cancel();
            solidcraft_engine::doc::progress::watch(progress, || h.app.session.execute("doc.open", &json!({"path": stopped, "reuse_import": false})))
                .unwrap();
            assert!(h.app.session.model.results.iter().all(|r| r.skipped), "nothing was built after Cancel");
            crate::documents::new_tab(&mut h.app);
            h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4})).unwrap();
            h.app.run("file.save_as", json!({"path": h.dir.join("plain.sc").to_string_lossy()})).unwrap();
            h.app.run("solid.sphere", json!({"diameter": 3})).unwrap();
            // A later design with only a print-face notice must not hide an earlier warning.
            crate::documents::new_tab(&mut h.app);
            h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Lid"})).unwrap();
            h.app.run("file.save_as", json!({"path": h.dir.join("tail.sc").to_string_lossy()})).unwrap();
            h.app.run("body.print_face", json!({"body": "Lid", "point": [20, 5, 2.5]})).unwrap();
            // A default name takes the file's when saved: the warnings use the name after it.
            crate::documents::for_each_session_mut(&mut h.app, |_, _, session| {
                if ["block", "stopped"].contains(&session.doc.name.as_str()) {
                    std::sync::Arc::make_mut(&mut session.doc).name = "Untitled".into();
                }
            });
            h.app.messages.clear();

            if window {
                assert!(super::start_all(&mut h.app));
                super::tick(&mut h.app, true);
            } else {
                assert_eq!(h.app.run("file.save_all", json!({})).unwrap()["saved_count"], 4);
            }

            let log: Vec<(&str, bool)> = h.app.messages.iter().map(|m| (m.text.as_str(), m.error)).collect();
            assert!(log.iter().any(|(m, error)| m.starts_with("block: ") && m.contains("print faces of Block") && !error), "{window}: {log:?}");
            assert!(
                log.iter().any(|(m, error)| m.starts_with("stopped: ") && m.contains("there are no evaluated bodies to cache") && *error),
                "{window}: {log:?}"
            );
            assert!(!log.iter().any(|(m, _)| m.starts_with("plain: ")), "{window}: {log:?}");
            let (text, _, error) = h.app.status.clone().unwrap_or_default();
            assert!(text.starts_with("stopped: ") && error, "{window}: {text}");
        }
    }

    /// An assembly whose links are one past the link graph limit, opened in the window.
    fn open_over_limit_assembly(h: &mut crate::scenario::Harness) {
        let source = h.dir.join("assembly.sc");
        let mut assembly = solidcraft_engine::doc::Document::new("Assembly");
        let missing = solidcraft_engine::doc::DesignLink { path: "Missing.sc".into(), feature: 1, ..Default::default() };
        assembly.links = (1..=65_537).map(|id| (id, missing.clone())).collect();
        std::fs::write(&source, solidcraft_engine::io::write_design(&assembly).unwrap()).unwrap();
        h.app.run("doc.open", json!({"path": source.to_string_lossy()})).unwrap();
    }

    /// Save As to a new file whose link check stops at its limit says so as the Design links
    /// notice an open of that file gives, not as an error.
    #[test]
    fn save_as_shows_an_incomplete_link_check_as_a_design_links_notice() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        open_over_limit_assembly(&mut h);
        let copy = h.dir.join("copy.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": copy.to_string_lossy()})), "Save As runs on a worker");
        super::tick(&mut h.app, true);
        assert!(copy.exists() && !h.app.session.is_dirty());
        let (text, _, error) = h.app.status.clone().unwrap_or_default();
        assert!(!error, "{text}");
        assert_eq!(
            text,
            "Design links: The link check for copy.sc reached its limit. No cycle was found in the links checked. You can continue using the design."
        );
    }

    /// The Design links notice stays on the status line when the same save leaves a print face
    /// out; the print-face line goes to the messages list (#30189).
    #[test]
    fn a_design_links_notice_stays_on_the_status_line_beside_a_print_face_left_out() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        open_over_limit_assembly(&mut h);
        h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("body.print_face", json!({"body": "Block", "point": [20, 5, 2.5]})).unwrap();
        assert!(!h.app.preferences.keep_print_faces);
        let copy = h.dir.join("copy.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": copy.to_string_lossy()})));
        super::tick(&mut h.app, true);
        let (text, _, error) = h.app.status.clone().unwrap_or_default();
        assert!(text.starts_with("Design links: The link check for copy.sc reached its limit.") && !error, "{text}");
        let log: Vec<(&str, bool)> = h.app.messages.iter().map(|m| (m.text.as_str(), m.error)).collect();
        assert!(log.iter().any(|(m, error)| m.contains("print faces of Block") && !error), "{log:?}");
    }

    /// The notice is in the window's language, though the save runs on a worker thread.
    #[cfg(unix)]
    #[test]
    fn save_as_shows_an_incomplete_link_check_in_the_window_language() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.language = "de".into();
        open_over_limit_assembly(&mut h);
        let copy = h.dir.join("copy.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": copy.to_string_lossy()})));
        super::tick(&mut h.app, true);
        let (text, _, error) = h.app.status.clone().unwrap_or_default();
        assert!(!error, "{text}");
        assert!(text.starts_with("Konstruktionsverknüpfungen: Die Verknüpfungsprüfung für copy.sc "), "{text}");
    }

    /// A save beside an open sketch leaves the model cache out, which is no error: the window says
    /// the design was saved (#37243).
    #[test]
    fn a_save_with_a_sketch_open_says_the_design_was_saved() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 20, "height": 10})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [40, 0]]})).unwrap();
        let path = h.dir.join("open-sketch.sc");
        assert!(super::start(&mut h.app, "file.save_as", json!({"path": path.to_string_lossy()})));
        super::tick(&mut h.app, true);
        assert!(path.exists() && !h.app.session.is_dirty());
        let (text, _, error) = h.app.status.clone().unwrap_or_default();
        assert!(!error && text.contains("open-sketch.sc"), "{text}");
    }

    /// Another save warning beside the link notice is still shown, as an error.
    #[test]
    fn another_save_warning_beside_the_link_notice_stays_an_error() {
        let mut h = crate::scenario::Harness::new();
        let links = "The link check for copy.sc reached its limit.";
        h.app.status = None;
        super::show_warning(&mut h.app, &Ok(json!({"warnings": [links], "link_warning": links})));
        assert!(h.app.status.is_none(), "{:?}", h.app.status);
        let preview = "The 3D preview for file browsers was not saved: Body1 was not drawn yet.";
        super::show_warning(&mut h.app, &Ok(json!({"warnings": [preview], "preview_not_saved": preview})));
        assert!(h.app.status.is_none(), "{:?}", h.app.status);
        // Nor does Save All show it, while it still shows what else a design's save warned of.
        let saved = [("Plain".to_string(), json!({"warnings": [preview], "preview_not_saved": preview}))];
        super::report_save_all(&mut h.app, &saved, &["Plain.sc".into()], &[], &[], 0);
        assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| !error && !text.contains("preview")), "{:?}", h.app.status);
        let saved = [("Plain".to_string(), json!({"warnings": ["Model cache not saved.", preview], "preview_not_saved": preview}))];
        super::report_save_all(&mut h.app, &saved, &["Plain.sc".into()], &[], &[], 0);
        assert!(h.app.status.as_ref().is_some_and(|(text, _, error)| *error && text.contains("cache")), "{:?}", h.app.status);
        super::show_warning(&mut h.app, &Ok(json!({"warnings": ["Model cache not saved.", links], "link_warning": links})));
        assert_eq!(h.app.status.as_ref().map(|(text, _, error)| (text.as_str(), *error)), Some(("Model cache not saved.", true)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn completed_save_for_another_tab_is_not_adopted_by_the_active_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let path_a = h.dir.join("DesignA.sc");
        h.app.run("file.save_as", json!({"path": path_a.to_string_lossy()})).unwrap();
        let uid_a = h.app.session.uid;
        let doc_id_a = h.app.session.document_id.clone();
        let disk_a = h.app.session.disk;
        h.app.run("solid.box", json!({"length": 2, "width": 2, "height": 2, "operation": "new"})).unwrap();
        assert!(h.app.session.is_dirty());

        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.sphere", json!({"diameter": 8})).unwrap();
        let uid_b = h.app.session.uid;
        let path_b = h.dir.join("DesignB.sc");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut copy_b = h.app.session.scratch();
        let result = copy_b.execute("file.save_as", &json!({"path": path_b.to_string_lossy()}));
        assert!(result.is_ok(), "{result:?}");
        tx.send((copy_b, result)).unwrap();

        // Switch back to design A before design B's worker save is collected.
        crate::documents::switch(&mut h.app, 0);
        assert_eq!((h.app.session.uid, h.app.session.document_id.as_str()), (uid_a, doc_id_a.as_str()));
        h.app.saving = Some(super::Saving::single("file.save_as", rx, Default::default()));

        super::tick(&mut h.app, false);

        assert_eq!(h.app.session.path.as_deref(), path_a.to_str(), "design A must keep its own path");
        assert_eq!(h.app.session.disk, disk_a, "design A must keep its own disk fingerprint");
        assert!(h.app.session.is_dirty(), "design A must remain dirty");

        let owner_b = crate::documents::open_sessions(&h.app).into_iter().find(|s| s.uid == uid_b).unwrap();
        assert_eq!(owner_b.path.as_deref(), path_b.to_str(), "design B must adopt its saved path");
        assert!(!owner_b.is_dirty(), "design B must become clean");
    }

    /// An agent's save sent through the control channel, run as `run_control` runs it: on the
    /// window thread in a headless app (`apply_off_thread` unset), as before #29137, otherwise on
    /// the save worker. Its reply once the save is taken up.
    fn agent_save(h: &mut crate::scenario::Harness, command: &str, params: Value, off_thread: bool) -> Value {
        h.app.apply_off_thread = off_thread.then_some(std::time::Duration::ZERO);
        let request = json!({"command": command, "params": params, "param_check": "warn"});
        let (request, reply) = crate::control::ControlRequest::new("engine.execute", request);
        h.app.run_control(&h.ctx, request);
        if off_thread {
            // Under way on the worker: only the window's tick takes it up, and answers.
            assert_eq!(h.app.saving.as_ref().map(super::Saving::command), Some(command));
            assert!(reply.try_recv().is_err(), "answered once the save is taken up");
            super::tick(&mut h.app, true);
        }
        assert!(h.app.saving.is_none());
        reply.try_recv().expect("the save is answered")
    }

    /// The entries of the `.sc` file at `path`, by name.
    fn entries(path: &std::path::Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        use std::io::Read as _;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(std::fs::read(path).unwrap())).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut entry = zip.by_index(i).unwrap();
                let name = entry.name().unwrap().into_owned();
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                (name, bytes)
            })
            .collect()
    }

    /// The entries two saves of the same design wrote differently, apart from the saved model's
    /// manifest (`cache/model.json`), which two saves by the same path already write differently
    /// (#28896). Both files have the same entries, and the design itself (`document.json`) is the same.
    fn entries_differing(a: &std::path::Path, b: &std::path::Path) -> Vec<String> {
        let (a, b) = (entries(a), entries(b));
        assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>(), "the same entries");
        assert!(a.get("document.json").is_some_and(|doc| Some(doc) == b.get("document.json")), "the same design");
        a.iter().filter(|(name, bytes)| name.as_str() != "cache/model.json" && b.get(*name) != Some(*bytes)).map(|(name, _)| name.clone()).collect()
    }

    /// A save's reply, status line (text, error) and last echo, and whether the design is unsaved.
    type Left = (Value, Option<(String, bool)>, Option<String>, bool);

    /// What an agent's save to `path` left, with `path` written `<file>`.
    fn left_by_save(h: &crate::scenario::Harness, reply: &Value, path: &std::path::Path) -> Left {
        let path = path.to_string_lossy();
        let named = |text: &str| text.replace(path.as_ref(), "<file>");
        let mut reply = reply.clone();
        // Compare the path before JSON escaping doubles the backslashes on Windows.
        if reply["ok"] == true {
            assert_eq!(reply["result"]["path"], path.as_ref());
            reply["result"]["path"] = json!("<file>");
        }
        // The numbers go on from one save to the next: only whether the save changed the design.
        let moved = reply["revisions"]["after"].as_u64().unwrap() > reply["revisions"]["before"].as_u64().unwrap();
        reply["revisions"] = json!(moved);
        let status = h.app.status.as_ref().map(|(text, _, error)| (named(text), *error));
        (reply, status, h.app.session.log.last().map(|line| named(line)), h.app.session.is_dirty())
    }

    /// #29137: an agent's save is written on the worker the window's own Save is written on, and
    /// is taken up and answered as one written on the window thread: the same reply, file
    /// entries, document, echo and status line.
    #[test]
    fn an_agents_save_is_written_on_the_save_worker_and_answered_as_on_the_window_thread() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let file = |folder: &str| {
            let dir = h.dir.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            dir.join("Plate.sc")
        };
        let (first, worker_file, here_file) = (file("first"), file("worker"), file("here"));
        // The design gets its name and a file; each save below writes it again to another file.
        assert_eq!(agent_save(&mut h, "file.save", json!({"path": first}), false)["ok"], true);
        let doc = h.app.session.doc.to_json();
        let worker = agent_save(&mut h, "file.save", json!({"path": worker_file}), true);
        let worker_left = left_by_save(&h, &worker, &worker_file);
        assert_eq!(h.app.session.path.as_deref(), worker_file.to_str());
        assert_eq!(h.app.session.doc.to_json(), doc);
        let here = agent_save(&mut h, "file.save", json!({"path": here_file}), false);
        let here_left = left_by_save(&h, &here, &here_file);
        assert_eq!(h.app.session.path.as_deref(), here_file.to_str());
        assert_eq!(h.app.session.doc.to_json(), doc);
        assert_eq!(worker["ok"], true, "{worker}");
        assert_eq!(worker["param_check"], "warn", "{worker}");
        assert_eq!(worker_left, here_left);
        assert!(!worker_left.3, "saved");
        assert_eq!(entries_differing(&worker_file, &here_file), Vec::<String>::new());
        assert!(h.app.home.recent.iter().any(|r| r.as_str() == worker_file.to_str().unwrap()), "{:?}", h.app.home.recent);
    }

    /// #29137: an agent's save that fails says so as one written on the window thread does: the
    /// same reply, status line and echo, nothing written, and the design still to save.
    #[test]
    fn an_agents_failed_save_answers_as_on_the_window_thread() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let bad = h.dir.join("missing").join("Plate.sc");
        let here = agent_save(&mut h, "file.save", json!({"path": bad}), false);
        let here_left = left_by_save(&h, &here, &bad);
        h.app.status = None;
        let worker = agent_save(&mut h, "file.save", json!({"path": bad}), true);
        assert_eq!(worker["ok"], false, "{worker}");
        assert_eq!(left_by_save(&h, &worker, &bad), here_left);
        assert!(here_left.1.as_ref().is_some_and(|(_, error)| *error), "{here_left:?}");
        assert!(h.app.session.is_dirty() && h.app.session.path.is_none() && !bad.exists());
    }

    /// #29137: while an agent's save is written, the design waits as it does for the window's own
    /// Save. The person's commands are refused, the tabs can't be switched or closed, and the
    /// agent's next design change (here a second save) waits its turn and runs after it. A change
    /// that reaches the design past those guards is not in the file, and leaves it to save.
    #[test]
    fn an_agents_save_under_way_holds_the_design_as_the_windows_save_does() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        crate::documents::new_tab(&mut h.app);
        crate::documents::switch(&mut h.app, 0);
        let uid = h.app.session.uid;
        let (first, second) = (h.dir.join("First.sc"), h.dir.join("Second.sc"));
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let save = |command: &str, path: &std::path::Path| {
            crate::control::ControlRequest::new("engine.execute", json!({"command": command, "params": {"path": path}}))
        };
        let ((a, a_reply), (b, b_reply)) = (save("file.save", &first), save("file.save_as", &second));
        tx.send(a).unwrap();
        tx.send(b).unwrap();
        h.app.drain_control(&h.ctx);
        assert_eq!(h.app.saving.as_ref().map(super::Saving::command), Some("file.save"));
        assert!(a_reply.try_recv().is_err() && b_reply.try_recv().is_err(), "the second save waits for the first");
        assert!(h.app.run("solid.sphere", json!({"diameter": 4})).is_err());
        crate::documents::switch(&mut h.app, 1);
        crate::documents::close(&mut h.app, 0, true);
        assert_eq!((h.app.docs.count(), h.app.session.uid), (2, uid), "the same tabs, the same one shown");
        h.app.session.execute("solid.sphere", &json!({"diameter": 4})).unwrap();
        super::tick(&mut h.app, true);
        assert_eq!(a_reply.try_recv().unwrap()["ok"], true);
        assert!(b_reply.try_recv().is_err(), "taken up in its turn, not before");
        assert_eq!(h.app.session.path.as_deref(), first.to_str());
        assert!(h.app.session.is_dirty(), "the sphere is not in the file");
        let read = |path: &std::path::Path| solidcraft_engine::io::read_design(&std::fs::read(path).unwrap()).unwrap().features.len();
        assert_eq!(read(&first), 1);
        h.app.drain_control(&h.ctx);
        assert_eq!(h.app.saving.as_ref().map(super::Saving::command), Some("file.save_as"));
        super::tick(&mut h.app, true);
        assert_eq!(b_reply.try_recv().unwrap()["ok"], true);
        assert!(!h.app.session.is_dirty());
        assert_eq!(h.app.session.path.as_deref(), second.to_str());
        assert_eq!(read(&second), 2);
    }

    /// #29137, the maintainer's measure: how long an agent's `file.save` (MCP `save` with a path)
    /// holds the window on the benchmark's generated robot (`perf_big_tests::robot`, about 2,500
    /// bodies in nested components), and how long until its reply. "window thread" is the path
    /// main runs, which the head still runs for a headless app; "save worker" is the head's. Each
    /// round compares the two files entry by entry.
    ///
    /// `cargo test --profile profiling -p solidcraft-ui-egui --lib save_job::tests::agent_save_holds_the_window -- --ignored --exact --nocapture --test-threads=1`
    #[test]
    #[ignore = "a measurement, in the profiling profile"]
    fn agent_save_holds_the_window() {
        let scale = solidcraft_engine::geom::env::var("PERF_BIG_SCALE").and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.2);
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (id, params) in crate::perf_big_tests::robot(scale) {
            h.app.session.execute(&id, &params).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let bodies = h.app.session.world_state().unwrap().bodies.len();
        let mut differing_designs = Vec::new();
        for round in 0..3 {
            // Each save to a file of the same name, in a folder of its own: a design named after
            // its file would otherwise be renamed by each save, and its file say so.
            let mut files = Vec::new();
            for (label, off_thread) in [("window thread", false), ("save worker", true), ("window thread", false), ("save worker", true)] {
                let dir = h.dir.join(format!("round-{round}-{}", files.len()));
                std::fs::create_dir_all(&dir).unwrap();
                let path = dir.join("robot.sc");
                h.app.apply_off_thread = off_thread.then_some(std::time::Duration::ZERO);
                let (request, reply) =
                    crate::control::ControlRequest::new("engine.execute", json!({"command": "file.save", "params": {"path": path}}));
                let began = std::time::Instant::now();
                h.app.run_control(&h.ctx, request);
                let held = began.elapsed().as_secs_f64() * 1000.0;
                super::tick(&mut h.app, true);
                let total = began.elapsed().as_secs_f64() * 1000.0;
                let reply = reply.try_recv().unwrap();
                assert_eq!(reply["ok"], true, "{reply}");
                let size = std::fs::metadata(&path).unwrap().len();
                eprintln!("AGENT_SAVE bodies={bodies} round={round} path={label:?} held_ms={held:.1} total_ms={total:.1} bytes={size}");
                files.push(path);
            }
            // The window thread against the worker, and each path against itself.
            for (pair, a, b) in [("window/worker", 0, 1), ("window/worker", 2, 3), ("window/window", 0, 2), ("worker/worker", 1, 3)] {
                let (ea, eb) = (entries(&files[a]), entries(&files[b]));
                let differing: Vec<_> = ea
                    .iter()
                    .filter(|(name, bytes)| eb.get(*name) != Some(*bytes))
                    .map(|(name, bytes)| (name.as_str(), bytes.len(), eb.get(name).map(Vec::len)))
                    .collect();
                eprintln!("AGENT_SAVE_ENTRIES round={round} {pair} entries={}/{} differing={differing:?}", ea.len(), eb.len());
                if let (Some(da), Some(db)) = (ea.get("document.json"), eb.get("document.json"))
                    && da != db
                {
                    let at = da.iter().zip(db).position(|(x, y)| x != y).unwrap_or(da.len().min(db.len()));
                    let around = |d: &[u8]| String::from_utf8_lossy(&d[at.saturating_sub(120)..(at + 120).min(d.len())]).into_owned();
                    eprintln!("AGENT_SAVE_DOCUMENT round={round} {pair} first_difference_at={at}\n  a: {:?}\n  b: {:?}", around(da), around(db));
                    if pair == "window/worker" {
                        differing_designs.push(format!("round {round}"));
                    }
                }
            }
        }
        assert!(differing_designs.is_empty(), "document.json differs between the window thread and the worker: {differing_designs:?}");
    }

    fn wait_background_reply(h: &mut crate::scenario::Harness, reply: &Receiver<Value>) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            h.app.poll_control_jobs(&h.ctx);
            h.app.drain_control(&h.ctx);
            if let Ok(v) = reply.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "background save did not reply in time");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn bg_save_harness(off_thread: bool) -> (crate::scenario::Harness, Sender<crate::control::ControlRequest>, String) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = off_thread.then_some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        h.app.session.settle_feature_checks(true);
        let doc_bg = h.app.session.document_id.clone();
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.box", json!({"length": 3, "width": 3, "height": 3})).unwrap();
        assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 1), "tab 0 is in the background");
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        (h, tx, doc_bg)
    }

    /// #35348: `file.save` and `file.save_as` targeting a background tab run off the window thread
    /// without blocking `drain_background_chat_jobs`, write valid reopenable `.sc` files, clear
    /// `dirty` on the background slot, leave the foreground tab untouched, and return the exact
    /// same JSON reply and file entries as synchronous execution.
    #[test]
    fn background_tab_save_and_save_as_run_off_thread() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let dir = h.dir.join("bg-off-thread");
        std::fs::create_dir_all(&dir).unwrap();
        let path_save = dir.join("Plate.sc");
        let path_save_as = dir.join("PlateCopy.sc");

        let (release_save, gate_save) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate_save)));
        let (req, reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": doc_bg, "command": "file.save", "params": {"path": path_save}, "param_check": "warn"}),
        );
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving(), "file.save leaves the window thread");
        assert!(h.app.saving.is_none(), "foreground app.saving is untouched");
        assert!(reply.try_recv().is_err(), "drain_background_chat_jobs does not block for the save");
        assert!(h.app.docs.slot(0).unwrap().session.is_dirty(), "still dirty until the worker finishes");

        release_save.send(()).unwrap();
        let save_reply = wait_background_reply(&mut h, &reply);
        h.app.apply_gate = None;
        assert_eq!(save_reply["ok"], true, "{save_reply}");
        assert_eq!(save_reply["param_check"], "warn", "{save_reply}");
        assert_eq!(save_reply["result"]["path"], path_save.to_string_lossy().as_ref());
        assert_eq!(h.app.docs.active, 1, "active foreground tab stays active");
        assert!(h.app.session.is_dirty() && h.app.session.path.is_none(), "foreground tab stays untouched");
        let slot = h.app.docs.slot(0).unwrap();
        assert!(!slot.jobs.chat_jobs.is_saving() && slot.jobs.chat_jobs.job.is_none());
        assert_eq!(slot.session.path.as_deref(), path_save.to_str());
        assert!(!slot.session.is_dirty(), "background slot is clean after save");
        assert!(h.app.home.recent.iter().any(|r| r.as_str() == path_save.to_str().unwrap()));
        let mut reopened = solidcraft_engine_app::session();
        reopened.execute("doc.open", &json!({"path": path_save})).unwrap();
        assert_eq!(reopened.doc.features.len(), 2);

        // Compare against synchronous execution on a twin background tab.
        let (mut twin, twin_tx, twin_doc_bg) = bg_save_harness(false);
        let sync_dir = h.dir.join("bg-sync");
        std::fs::create_dir_all(&sync_dir).unwrap();
        let sync_path = sync_dir.join("Plate.sc");
        let (sync_req, sync_reply_rx) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": twin_doc_bg, "command": "file.save", "params": {"path": sync_path}, "param_check": "warn"}),
        );
        twin_tx.send(sync_req).unwrap();
        twin.app.drain_control(&twin.ctx);
        let mut sync_reply = sync_reply_rx.try_recv().expect("synchronous save replies immediately");
        let mut async_reply = save_reply.clone();
        async_reply["result"]["path"] = json!("<file>");
        sync_reply["result"]["path"] = json!("<file>");
        assert_eq!(async_reply["result"]["bytes"].as_u64(), Some(std::fs::metadata(&path_save).unwrap().len()));
        assert_eq!(sync_reply["result"]["bytes"].as_u64(), Some(std::fs::metadata(&sync_path).unwrap().len()));
        async_reply["result"]["bytes"] = json!("<bytes>");
        sync_reply["result"]["bytes"] = json!("<bytes>");
        assert_eq!(async_reply, sync_reply, "off-thread reply matches synchronous reply");
        assert_eq!(entries_differing(&path_save, &sync_path), Vec::<String>::new());

        // Now dirty the background slot again and verify `file.save_as` also runs off-thread.
        h.app
            .docs
            .slot_mut(0)
            .unwrap()
            .session
            .execute("solid.box", &json!({"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}))
            .unwrap();
        assert!(h.app.docs.slot(0).unwrap().session.is_dirty());
        let (release_save_as, gate_save_as) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate_save_as)));
        let (req, reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path_save_as}}),
        );
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving(), "file.save_as leaves the window thread");
        assert!(reply.try_recv().is_err());

        release_save_as.send(()).unwrap();
        let save_as_reply = wait_background_reply(&mut h, &reply);
        h.app.apply_gate = None;
        assert_eq!(save_as_reply["ok"], true, "{save_as_reply}");
        assert_eq!(save_as_reply["result"]["path"], path_save_as.to_string_lossy().as_ref());
        let slot = h.app.docs.slot(0).unwrap();
        assert_eq!(slot.session.path.as_deref(), path_save_as.to_str());
        assert!(!slot.session.is_dirty(), "background slot is clean after file.save_as");
        let mut reopened_as = solidcraft_engine_app::session();
        reopened_as.execute("doc.open", &json!({"path": path_save_as})).unwrap();
        assert_eq!(reopened_as.doc.features.len(), 3);
    }

    /// #35348: a modification applied to the background slot while its save worker is in flight
    /// is never overwritten and keeps the slot dirty when the older snapshot finishes saving.
    #[test]
    fn concurrent_edit_during_background_save_keeps_slot_dirty() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path = h.dir.join("ConcurrentBg.sc");
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (req, reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {"path": path}}));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving());
        assert!(reply.try_recv().is_err());

        // Mutate the background slot while the worker is still writing the 2-feature snapshot.
        h.app
            .docs
            .slot_mut(0)
            .unwrap()
            .session
            .execute("solid.box", &json!({"corner": [30, 0, 0], "length": 4, "width": 4, "height": 4, "operation": "new_body"}))
            .unwrap();
        assert_eq!(h.app.docs.slot(0).unwrap().session.doc.features.len(), 3);

        release.send(()).unwrap();
        let save_reply = wait_background_reply(&mut h, &reply);
        h.app.apply_gate = None;
        assert_eq!(save_reply["ok"], true, "{save_reply}");
        let slot = h.app.docs.slot(0).unwrap();
        assert_eq!(slot.session.path.as_deref(), path.to_str());
        assert_eq!(slot.session.doc.features.len(), 3, "concurrent edit is preserved");
        assert!(slot.session.is_dirty(), "concurrent edit made during worker save stays dirty");
        assert_eq!(solidcraft_engine::io::read_design(&std::fs::read(&path).unwrap()).unwrap().features.len(), 2);
    }

    /// #35348: switching to a background tab while its off-thread save is still running transfers
    /// the job cleanly to the foreground `chat_jobs` and lands the completion without loss.
    #[test]
    fn switching_to_background_tab_during_save_lands_cleanly_in_foreground() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path = h.dir.join("SwitchedDuringSave.sc");
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (req, reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path}}));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving());
        assert!(!h.app.chat_jobs.is_saving());

        // User clicks the background tab while the save worker is still running.
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.docs.active, 0);
        assert!(h.app.chat_jobs.is_saving(), "in-flight save transferred from slot to foreground chat_jobs");
        assert!(h.app.docs.slot(1).unwrap().jobs.chat_jobs.job.is_none());
        assert!(h.app.run("file.save", json!({})).is_err(), "concurrent foreground save is refused while worker runs");

        release.send(()).unwrap();
        let save_reply = wait_background_reply(&mut h, &reply);
        h.app.apply_gate = None;
        assert_eq!(save_reply["ok"], true, "{save_reply}");
        assert_eq!(save_reply["result"]["path"], path.to_string_lossy().as_ref());
        assert!(!h.app.chat_jobs.is_saving() && h.app.chat_jobs.job.is_none());
        assert_eq!(h.app.session.path.as_deref(), path.to_str());
        assert!(!h.app.session.is_dirty(), "tab-switch view refresh does not leave the saved design dirty");
        assert!(h.app.home.recent.iter().any(|r| r.as_str() == path.to_str().unwrap()));
        let mut reopened = solidcraft_engine_app::session();
        reopened.execute("doc.open", &json!({"path": path})).unwrap();
        assert_eq!(reopened.doc.features.len(), 2);
    }

    /// #35348: `document.close` refuses closing a background tab while its off-thread save is in
    /// flight, and a forced tab close cancels the save cleanly without affecting other tabs.
    #[test]
    fn closing_background_tab_during_save_refuses_clean_close_and_cancels_on_force() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path = h.dir.join("ClosedDuringSave.sc");
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (req, save_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path}}));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving());

        let (close_req, close_reply) = crate::control::ControlRequest::new("document.close", json!({"document": doc_bg, "discard": true}));
        tx.send(close_req).unwrap();
        h.app.drain_control(&h.ctx);
        let closed = close_reply.try_recv().expect("document.close replies immediately");
        assert_eq!(closed["ok"], false, "{closed}");
        assert_eq!(h.app.docs.count(), 2, "tab stays open while save worker is in flight");

        crate::documents::close(&mut h.app, 0, true);
        assert_eq!(h.app.docs.count(), 1);
        let cancelled = save_reply.try_recv().expect("forced close answers the cancelled save");
        assert_eq!(cancelled["ok"], false, "{cancelled}");
        let _ = release.send(());
        h.app.apply_gate = None;
        h.app.poll_control_jobs(&h.ctx);
        assert!(h.app.session.is_dirty(), "remaining tab is unaffected");
    }

    /// #35348: a background tab's off-thread save keeps implicit `metadata.also_export` in the
    /// `"save"` worker so `also_exported` results stay in the reply (matching synchronous
    /// execution), does not queue a duplicate deferred `also_export::after_save`, and enforces the
    /// caller's `allow_paths` scope on every sibling export.
    #[test]
    fn background_tab_save_preserves_implicit_also_export_and_enforces_allow_paths() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        h.app.docs.slot_mut(0).unwrap().session.execute("document.metadata.set", &json!({"key": "also_export", "value": ["stl"]})).unwrap();
        let allowed = h.dir.join("allowed");
        std::fs::create_dir_all(&allowed).unwrap();
        let path_ok = allowed.join("Bracket.sc");

        let (req, reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({
                "document": doc_bg,
                "command": "file.save",
                "params": {"path": path_ok},
                "allow_paths": [allowed.to_string_lossy()],
            }),
        );
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        let save_reply = wait_background_reply(&mut h, &reply);
        assert_eq!(save_reply["ok"], true, "{save_reply}");
        let expected_stl = allowed.join("Bracket.stl");
        assert!(expected_stl.is_file(), "implicit metadata.also_export wrote sibling STL");
        assert_eq!(
            save_reply["result"]["also_exported"],
            json!([{"format": "stl", "path": expected_stl.to_string_lossy()}]),
            "reply preserves implicit also_exported results: {save_reply}"
        );
        assert!(h.app.also_exports.is_empty(), "background save must not also queue deferred after_save");

        #[cfg(unix)]
        {
            let outside = h.dir.join("outside");
            std::fs::create_dir_all(&outside).unwrap();
            let escaped = outside.join("escaped.stl");
            std::fs::write(&escaped, b"sentinel").unwrap();
            let path_link = allowed.join("LinkTest.sc");
            std::os::unix::fs::symlink(&escaped, allowed.join("LinkTest.stl")).unwrap();
            let (req, reply) = crate::control::ControlRequest::new(
                "engine.execute",
                json!({
                    "document": doc_bg,
                    "command": "file.save_as",
                    "params": {"path": path_link},
                    "allow_paths": [allowed.to_string_lossy()],
                }),
            );
            tx.send(req).unwrap();
            h.app.drain_control(&h.ctx);
            let link_reply = wait_background_reply(&mut h, &reply);
            assert_eq!(link_reply["ok"], true, "{link_reply}");
            assert!(path_link.is_file());
            let entries = link_reply["result"]["also_exported"].as_array().expect("also_exported array");
            assert_eq!(entries.len(), 1, "{link_reply}");
            assert_eq!(entries[0]["format"], "stl");
            assert!(entries[0]["error"].as_str().is_some(), "symlink outside allow_paths must be refused: {link_reply}");
            assert_eq!(std::fs::read(&escaped).unwrap(), b"sentinel", "outside target must remain untouched");
            assert!(h.app.also_exports.is_empty());
        }
    }

    /// #35348: `file.save_all` must still save other dirty tabs when the active tab has a
    /// background-started `chat_jobs` save in flight, skipping only the busy saving tab.
    #[test]
    fn file_save_all_saves_other_dirty_tabs_while_active_tab_has_chat_save_in_flight() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path_bg = h.dir.join("TabBg.sc");
        let path_other = h.dir.join("TabOther.sc");

        // Give tab 1 (active) a file path and leave it dirty.
        h.app.run("file.save_as", json!({"path": path_other})).unwrap();
        h.app.run("solid.sphere", json!({"diameter": 2})).unwrap();
        assert!(h.app.session.is_dirty());

        // Give tab 0 (background) a file path and leave it dirty.
        {
            let slot0 = h.app.docs.slot_mut(0).unwrap();
            slot0.session.execute("file.save_as", &json!({"path": path_bg})).unwrap();
            slot0
                .session
                .execute("solid.box", &json!({"corner": [20, 0, 0], "length": 2, "width": 2, "height": 2, "operation": "new_body"}))
                .unwrap();
            assert!(slot0.session.is_dirty());
        }

        // Start a gated off-thread save on background tab 0, then switch to tab 0 so the in-flight
        // `chat_jobs` save becomes active.
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (req, reply) = crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving());

        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.docs.active, 0);
        assert!(h.app.chat_jobs.is_saving());
        assert!(h.app.run("file.save", json!({})).is_err(), "concurrent single save on the busy tab stays refused");

        let save_all = h.app.run("file.save_all", json!({})).expect("file.save_all saves non-busy dirty tabs");
        assert_eq!(save_all["saved_count"], 1, "{save_all}");
        assert_eq!(save_all["skipped_count"], 1, "{save_all}");
        assert_eq!(save_all["saved"][0]["path"], path_other.to_string_lossy().as_ref(), "{save_all}");
        assert_eq!(save_all["skipped"][0]["document_id"], doc_bg, "{save_all}");
        assert_eq!(save_all["skipped"][0]["reason"], "busy", "{save_all}");
        assert!(!h.app.docs.slot(1).unwrap().session.is_dirty(), "other dirty tab was saved");
        assert!(h.app.session.is_dirty(), "active busy tab stayed dirty while its worker is gated");

        release.send(()).unwrap();
        let save_reply = wait_background_reply(&mut h, &reply);
        h.app.apply_gate = None;
        assert_eq!(save_reply["ok"], true, "{save_reply}");
        assert!(!h.app.chat_jobs.is_saving());
        assert!(!h.app.session.is_dirty());
    }

    /// #35348: cancelling an in-flight background save replies immediately, but retains the
    /// draining worker handle so `is_saving()` stays true and blocks concurrent saves and closes
    /// until the worker exits and polling prunes it.
    #[test]
    fn cancelling_gated_background_save_keeps_is_saving_until_worker_drains() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path_cancelled = h.dir.join("Cancelled.sc");
        let path_after = h.dir.join("AfterDrain.sc");

        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (req1, reply1) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path_cancelled}}),
        );
        let ticket1 = req1.ticket.clone();
        tx.send(req1).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some());
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving());

        // Cancel the ticket while the worker is still blocked on the gate.
        ticket1.cancel();
        h.app.poll_control_jobs(&h.ctx);
        let cancelled = reply1.try_recv().expect("cancelled save replies immediately");
        assert_eq!(cancelled["ok"], false, "{cancelled}");
        {
            let slot = h.app.docs.slot(0).unwrap();
            assert!(slot.jobs.chat_jobs.job.is_none());
            assert!(slot.jobs.chat_jobs.is_saving(), "draining worker keeps is_saving() true");
            assert!(slot.jobs.chat_jobs.is_busy(), "draining worker keeps is_busy() true");
            assert!(!slot.jobs.is_idle(), "draining worker keeps DocJobs non-idle");
        }

        // Remove the gate for future workers: a second save and clean close must still wait/refuse
        // until the cancelled worker actually drains.
        h.app.apply_gate = None;
        let (req2, reply2) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path_after}}),
        );
        tx.send(req2).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_none(), "second save must not start while first worker drains");
        assert_eq!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.held.len(), 1, "second save stays held");
        assert!(reply2.try_recv().is_err());

        let (close_req, close_reply) = crate::control::ControlRequest::new("document.close", json!({"document": doc_bg, "discard": true}));
        tx.send(close_req).unwrap();
        h.app.drain_control(&h.ctx);
        let closed = close_reply.try_recv().expect("document.close replies immediately");
        assert_eq!(closed["ok"], false, "{closed}");
        assert_eq!(h.app.docs.count(), 2, "tab stays open while cancelled save worker drains");

        // Release the cancelled worker: polling prunes the draining save and the held save runs.
        release.send(()).unwrap();
        let save_after = wait_background_reply(&mut h, &reply2);
        assert_eq!(save_after["ok"], true, "{save_after}");
        let slot = h.app.docs.slot(0).unwrap();
        assert!(!slot.jobs.chat_jobs.is_saving());
        assert!(slot.jobs.chat_jobs.draining_saves.is_empty());
        assert_eq!(slot.session.path.as_deref(), path_after.to_str());
        assert!(!slot.session.is_dirty());
        assert!(path_after.is_file());
    }

    /// Cancelling a background `file.save` after its worker has already replaced the file on disk
    /// must still adopt the completed save's disk stamp so the next `file.save` without
    /// `overwrite: true` succeeds.
    #[test]
    fn cancelled_background_save_after_write_adopts_stamp_for_next_save() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path = h.dir.join("Existing.sc");

        // Initial save so the background tab has a path and disk stamp.
        let (init_req, init_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path}}));
        tx.send(init_req).unwrap();
        let init = wait_background_reply(&mut h, &init_reply);
        assert_eq!(init["ok"], true, "{init}");
        let old_stamp = h.app.docs.slot(0).unwrap().session.disk;

        // Edit the background design so it is dirty and the next save writes different bytes.
        let (edit_req, edit_reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": doc_bg, "command": "solid.box", "params": {"length": 15, "width": 15, "height": 15, "corner": [20, 0, 0], "operation": "new_body"}}),
        );
        tx.send(edit_req).unwrap();
        let edited = wait_background_reply(&mut h, &edit_reply);
        assert_eq!(edited["ok"], true, "{edited}");
        assert!(h.app.docs.slot(0).unwrap().session.is_dirty());

        // Start a gated `file.save`, release the gate, wait until the worker writes the file and
        // finishes, then cancel the ticket before the next `poll_control_jobs`.
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (save_req, save_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        let ticket = save_req.ticket.clone();
        tx.send(save_req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some());

        h.app.apply_gate = None;
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let len_changed = std::fs::metadata(&path).ok().map(|m| m.len()) != old_stamp.as_ref().map(|d| d.len);
            if len_changed {
                // Give the worker a brief moment to push `outcome` + `done` after the atomic rename.
                std::thread::sleep(std::time::Duration::from_millis(50));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "gated background save never replaced the file");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        ticket.cancel();
        h.app.poll_control_jobs(&h.ctx);
        let cancelled = save_reply.try_recv().expect("cancelled save replies immediately");
        assert_eq!(cancelled["ok"], false, "{cancelled}");
        // Wait until any draining save finishes pruning, then verify the stamp was adopted.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving() {
            assert!(std::time::Instant::now() < deadline, "draining save did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.app.poll_control_jobs(&h.ctx);
        }
        assert!(!h.app.docs.slot(0).unwrap().session.is_dirty(), "completed save must be adopted into the tab");

        // Second `file.save` without `overwrite: true` must succeed (no false "changed on disk").
        let (save2_req, save2_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        tx.send(save2_req).unwrap();
        let save2 = wait_background_reply(&mut h, &save2_reply);
        assert_eq!(save2["ok"], true, "follow-up file.save without overwrite must succeed: {save2}");
    }

    /// Cancelling a first `file.save_as` (via `control.cancel` or Assistant Stop) after the worker
    /// wrote the file must adopt the new path and disk stamp so the tab knows its file and the
    /// next `file.save` works.
    #[test]
    fn cancelled_first_save_as_and_assistant_stop_adopt_completed_save() {
        use std::sync::atomic::{AtomicBool, Ordering};

        // 1. First `file.save_as` on an untitled background tab stopped by Assistant's Stop button.
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path = h.dir.join("FirstSaveAs.sc");
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let turn = std::sync::Arc::new(AtomicBool::new(true));
        let (mut req, reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path}}));
        req.chat_turn = Some(std::sync::Arc::clone(&turn));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some());

        h.app.apply_gate = None;
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !path.is_file() {
            assert!(std::time::Instant::now() < deadline, "first save_as never wrote the file");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));

        // Simulate Assistant Stop (`chat_turn` turned false).
        turn.store(false, Ordering::Relaxed);
        h.app.poll_control_jobs(&h.ctx);
        let stopped = reply.try_recv().expect("stopped chat save replies");
        assert_eq!(stopped["ok"], false, "{stopped}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving() {
            assert!(std::time::Instant::now() < deadline, "draining save did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.app.poll_control_jobs(&h.ctx);
        }
        assert_eq!(h.app.docs.slot(0).unwrap().session.path.as_deref(), path.to_str(), "tab must learn its path from the completed first save_as");
        assert!(!h.app.docs.slot(0).unwrap().session.is_dirty());

        let (save2_req, save2_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        tx.send(save2_req).unwrap();
        let save2 = wait_background_reply(&mut h, &save2_reply);
        assert_eq!(save2["ok"], true, "next file.save must work after adopted first save_as: {save2}");

        // 2. Switching to the saving tab and pressing Operations Stop (`stop_agent_command`) after
        // the file is written also adopts the save.
        let path2 = h.dir.join("StopAgentSaveAs.sc");
        let (release, gate) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(gate)));
        let (req3, reply3) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path2}}));
        tx.send(req3).unwrap();
        h.app.drain_control(&h.ctx);
        crate::documents::switch(&mut h.app, 0);
        assert!(h.app.chat_jobs.job.is_some());

        h.app.apply_gate = None;
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !path2.is_file() {
            assert!(std::time::Instant::now() < deadline, "switched save_as never wrote the file");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));

        h.app.stop_agent_command();
        let stopped3 = reply3.try_recv().expect("stop_agent_command replies");
        assert_eq!(stopped3["ok"], false, "{stopped3}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.chat_jobs.is_saving() {
            assert!(std::time::Instant::now() < deadline, "draining save did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.app.poll_control_jobs(&h.ctx);
        }
        assert_eq!(h.app.session.path.as_deref(), path2.to_str(), "stop_agent_command must adopt completed save");
        assert!(!h.app.session.is_dirty());
    }

    /// Cancelling a background save immediately after the design file appears on disk—while
    /// `also_export: ["step"]` is still running inside the same `file.save` / `file.save_as`
    /// command—must keep `Ok(_)` in `Session::execute` so `prune_draining_saves` adopts the new
    /// path and disk stamp, and a follow-up `file.save` without `overwrite` succeeds.
    #[test]
    fn cancelled_background_save_during_also_export_adopts_stamp_for_next_save() {
        let (mut h, tx, doc_bg) = bg_save_harness(true);
        let path = h.dir.join("AlsoExportStep.sc");

        // Add several bodies so STEP export after the `.sc` atomic rename takes measurable time.
        for i in 0..4 {
            let x = (i + 1) * 25;
            let (req, reply) = crate::control::ControlRequest::new(
                "engine.execute",
                json!({
                    "document": doc_bg,
                    "command": "solid.cylinder",
                    "params": {"radius": 8, "height": 20, "base": [x, 0, 0], "axis": [0, 0, 1], "operation": "new_body"}
                }),
            );
            tx.send(req).unwrap();
            let r = wait_background_reply(&mut h, &reply);
            assert_eq!(r["ok"], true, "{r}");
        }
        let (meta_req, meta_reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({"document": doc_bg, "command": "document.metadata.set", "params": {"key": "also_export", "value": ["step"]}}),
        );
        tx.send(meta_req).unwrap();
        let meta = wait_background_reply(&mut h, &meta_reply);
        assert_eq!(meta["ok"], true, "{meta}");

        // 1. First `file.save_as`: wait until the `.sc` file is on disk (no pause), cancel at once
        // while STEP export is running, let it drain, then verify `file.save` without `overwrite`.
        let (save_req, save_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save_as", "params": {"path": path}}));
        let ticket = save_req.ticket.clone();
        tx.send(save_req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !path.is_file() {
            assert!(std::time::Instant::now() < deadline, "background save_as never wrote the design file");
            std::thread::yield_now();
        }
        ticket.cancel();
        h.app.poll_control_jobs(&h.ctx);
        let cancelled = save_reply.try_recv().expect("cancelled save_as replies immediately");
        assert_eq!(cancelled["ok"], false, "{cancelled}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving() {
            assert!(std::time::Instant::now() < deadline, "draining save_as did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.app.poll_control_jobs(&h.ctx);
        }
        assert_eq!(h.app.docs.slot(0).unwrap().session.path.as_deref(), path.to_str(), "tab must adopt path after cancel during STEP export");
        assert!(!h.app.docs.slot(0).unwrap().session.is_dirty());

        let (follow_req, follow_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        tx.send(follow_req).unwrap();
        let follow = wait_background_reply(&mut h, &follow_reply);
        assert_eq!(follow["ok"], true, "follow-up file.save without overwrite must succeed after save_as cancel: {follow}");

        // 2. Existing-file `file.save`: edit the design, wait until the file size changes (no
        // pause), cancel at once during STEP export, drain, then send `file.save` without overwrite.
        let old_len = std::fs::metadata(&path).unwrap().len();
        let (edit_req, edit_reply) = crate::control::ControlRequest::new(
            "engine.execute",
            json!({
                "document": doc_bg,
                "command": "solid.cylinder",
                "params": {"radius": 8, "height": 20, "base": [150, 0, 0], "axis": [0, 0, 1], "operation": "new_body"}
            }),
        );
        tx.send(edit_req).unwrap();
        let edited = wait_background_reply(&mut h, &edit_reply);
        assert_eq!(edited["ok"], true, "{edited}");

        let (save2_req, save2_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        let ticket2 = save2_req.ticket.clone();
        tx.send(save2_req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while std::fs::metadata(&path).ok().map(|m| m.len()) == Some(old_len) {
            assert!(std::time::Instant::now() < deadline, "background file.save never replaced the design file");
            std::thread::yield_now();
        }
        ticket2.cancel();
        h.app.poll_control_jobs(&h.ctx);
        let cancelled2 = save2_reply.try_recv().expect("cancelled file.save replies immediately");
        assert_eq!(cancelled2["ok"], false, "{cancelled2}");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while h.app.docs.slot(0).unwrap().jobs.chat_jobs.is_saving() {
            assert!(std::time::Instant::now() < deadline, "draining file.save did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.app.poll_control_jobs(&h.ctx);
        }
        assert!(!h.app.docs.slot(0).unwrap().session.is_dirty(), "replaced file stamp must be adopted after cancel during STEP export");

        let (save3_req, save3_reply) =
            crate::control::ControlRequest::new("engine.execute", json!({"document": doc_bg, "command": "file.save", "params": {}}));
        tx.send(save3_req).unwrap();
        let save3 = wait_background_reply(&mut h, &save3_reply);
        assert_eq!(save3["ok"], true, "follow-up file.save without overwrite must succeed after file.save cancel: {save3}");
    }
}
