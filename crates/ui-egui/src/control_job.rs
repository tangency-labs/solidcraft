//! Control-channel (MCP) requests that compute off the window thread (#1989): an agent's slow
//! command (a boolean, a fillet, a big batch, an export) used to run on the window thread, and
//! the window froze until it was done: no redraw, no orbit, no way to stop it.
//!
//! The window thread still owns the design. What leaves it is the computing:
//! - **Design changes** (`engine.execute` of a modelling command, `engine.batch`,
//!   `engine.script`) are evaluated ahead on a copy of the session
//!   ([`solidcraft_engine::Session::ahead`]), as the history marker and undo are
//!   ([`crate::deferred`]); a batch's steps that leave the design as it is (a measure, a save) are
//!   passed over there and run here at their turn. What that computes is kept
//!   ([`solidcraft_engine::doc::KeptResults`]); once it is in, the request runs here for real, as
//!   it always did (undo step, recovery autosave, crash journal, agent cursor, reply), and finds
//!   every feature it computed there, whatever the bounded evaluation cache dropped meanwhile.
//!   One design change computes at a time; later ones wait their turn, in order.
//! - **A batch that only reads** (`inspect.free_occurrences`, `inspect.sweep_clearance`, …,
//!   [`reads_ahead`]) has its readings answered ahead on a copy ([`ReadAnswers`]); the batch then
//!   runs here as any other, but each of those steps takes its answer from there rather than
//!   computing it on the window thread.
//! - **Exports** (`file.export`, `file.save_mesh`) change nothing in the design: they run on a
//!   copy of it as it was when they were asked for, and their reply comes from there. Nothing
//!   waits behind them.
//!
//! Meanwhile the window goes on drawing the design as it was, `ui.*` requests and inspection are
//! answered, and a chip says which agent command is computing, with a Stop button. A person's
//! own edits meanwhile go first: the agent's command is then computed again for the design as it
//! is and lands after them, never in between. If the design itself was replaced (another tab, a
//! file opened) the agent's command is refused, saying so, and nothing is applied.
//!
//! Done within the app's wait ([`crate::dialogs::APPLY_AT_ONCE`]), a request just runs, as
//! before. Headless use, tests and the web build ([`SolveApp::apply_off_thread`] unset) run
//! everything at once, and so does the app with the preference off (Preferences > AI,
//! `agent_off_thread`, on by default).
//!
//! The client that sent a request can cancel it (`control.cancel`, through its [`Ticket`]): one
//! still waiting its turn is answered as cancelled without running, and one computing off the
//! window thread is stopped as Stop stops it. Its worker is told to stop too: the evaluation
//! skips the features it has not reached, and the kernel starts no further boolean
//! ([`solidcraft_engine::doc::progress`]); what it computed after that is not kept. One running
//! on the window thread can't be cancelled.
//!
//! In a configured native host, Form CAD reads share an immutable producer input and a bounded
//! awaiting queue regardless of the agent preference, including when the answer slots are full.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use serde_json::{Value, json};

use solidcraft_engine::doc::KeptResults;
use solidcraft_engine::doc::progress::Progress;

use crate::SolveApp;
use crate::control::ControlRequest;

pub use solidcraft_control::{Cancel, Ticket};

/// A stop flag for the work computing `ticket`'s request, which its cancel sets.
pub(crate) fn progress_of(ticket: &Ticket) -> Arc<Progress> {
    let progress = Arc::new(Progress::default());
    let stop = Arc::clone(&progress);
    ticket.on_stop(move || stop.cancel());
    progress
}

/// Order inspection registrations across worker completions and commands run on the window.
pub(crate) fn next_plugin_inspection() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The reply to a request its client cancelled before it ran.
pub(crate) fn cancelled_reply(method: &str) -> Value {
    let method: String = method.chars().take(128).collect();
    json!({"ok": false, "cancelled": true, "error": format!("cancelled: `{method}` was cancelled (control.cancel) before it ran; nothing was applied")})
}

/// The reply to a request its client cancelled while it computed off the window thread.
pub(crate) fn stopped_reply(label: &str, writes_file: bool) -> Value {
    let error = if writes_file {
        format!("stopped: `{label}` was cancelled (control.cancel) while it computed; the design is unchanged, but its file may still be written")
    } else {
        format!("stopped: `{label}` was cancelled (control.cancel) while it computed; nothing was applied")
    };
    json!({"ok": false, "stopped": true, "error": error})
}

/// The same stop flag reaches both evaluation and each parallel display worker.
pub(crate) fn warm_plugin_display(
    prepared: &solidcraft_engine::ComputedCommands,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    progress: &Progress,
) -> solidcraft_engine::Result<()> {
    prepared.warm_display(quality, || !progress.is_cancelled())
}

/// Areas whose commands only compute the design (no files written, nothing started outside the
/// app), so evaluating them ahead on a copy has no effect but a warm cache.
const AHEAD_AREAS: &[&str] = &[
    "appearance",
    "assembly",
    "body",
    "component",
    "config",
    "construct",
    "contact",
    "explode",
    "expr",
    "face",
    "frame",
    "joint",
    "material",
    "mesh",
    "model",
    "occurrence",
    "parameters",
    "parts",
    "plastic",
    "sheet",
    "sketch",
    "solid",
    "surface",
    "timeline",
];

/// Parameters that name a file or folder: a command given one runs here, as before.
const NAMES_A_FILE: &[&str] = &["path", "paths", "file", "files", "dir", "folder", "url", "out"];

/// Whether the command `id` (as registered) only reads the file its `params` name: a saved design
/// Insert Design or Relink Source links, which saves no file and runs no importer plugin. Its
/// `path` does not keep it here: an agent's batch that inserted a part and checked its clearances
/// ran whole on the window thread, which measured every pair there and froze for up to a minute
/// and a half. A file an importer plugin reads (another extension, or a `format`) still runs
/// here. The copy has no file of its own (`Session::scratch`): a design linked into itself is
/// refused by the window's run, as before, not by the copy.
fn only_reads_a_design(id: &str, params: &Value) -> bool {
    let Some(given) = params.as_object() else { return false };
    let path = given.get("path").and_then(Value::as_str).unwrap_or_default();
    // The extensions Insert Design reads itself, without an importer.
    let design = std::path::Path::new(path)
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| ["sc", "solidcraft", "json"].iter().any(|d| x.eq_ignore_ascii_case(d)));
    let reads = match id {
        "component.insert_design" => design && given.get("format").is_none_or(Value::is_null),
        "component.relink" => solidcraft_engine::io::is_design_path(path),
        _ => false,
    };
    reads && given.keys().all(|k| k == "path" || !NAMES_A_FILE.contains(&k.as_str()))
}

/// Commands that change nothing in the design and write a file: they run on a copy.
const ANSWERED_ON_A_COPY: &[&str] = &[
    // Opens, updates and saves the designs above a design, each in a session of its own, never
    // this one (a dry run, the default, saves none).
    "assembly.propagate",
    // Reads and writes files only. To another folder, it writes the design again with its links
    // changed, saved model included: seconds for a file of a few hundred megabytes.
    "file.copy",
    "file.export",
    "file.export_3mf",
    "file.export_mjcf",
    "file.export_obj",
    "file.export_parts",
    "file.export_sdf",
    "file.export_step",
    "file.export_stl",
    "file.export_urdf",
    "file.export_urdf_options",
    "file.save_mesh",
    "frame.export_cope_dxf",
];

/// Whether `id` is an export to a file its caller's folders (`scope`) don't let it write: it is
/// refused, so it lands no part drag's release ([`crate::joint_drag::land`]).
pub(crate) fn refused_export(id: &str, params: &Value, scope: Option<&solidcraft_engine::io::vfs::PathScope>) -> bool {
    // A variant's export names its files in a list of its own.
    let listed = params.get("export").and_then(|export| export.get("paths")).and_then(Value::as_array);
    let mut paths = params.get("path").into_iter().chain(listed.into_iter().flatten()).filter_map(Value::as_str);
    spec_id(id).is_some_and(|id| writes_on_a_copy(id, params)) && scope.is_some_and(|scope| paths.any(|path| scope.check_new(path).is_err()))
}

/// Whether `id`, answered on a copy, takes the design with the part where a release still computing
/// puts it: an export that is not refused. `assembly.propagate` reads the designs on disk.
fn takes_release(id: &str, params: &Value, scope: Option<&solidcraft_engine::io::vfs::PathScope>) -> bool {
    writes_on_a_copy(id, params) && id != "assembly.propagate" && !refused_export(id, params, scope)
}

/// Whether `req` runs [`refused_export`].
pub(crate) fn is_refused_export(req: &ControlRequest, scope: Option<&solidcraft_engine::io::vfs::PathScope>) -> bool {
    matches!(req.method.as_str(), "engine.execute" | "command")
        && executed(&req.params).is_some_and(|(id, params)| refused_export(id, &params, scope))
}

/// Commands that only read the design, which can take long on a large one (a measure of every
/// body, an inspection that measures them, #4604; a clearance or interference check of every pair
/// of bodies, minutes on an assembly of 150; exact hidden-line drawing views of a thousand-body
/// assembly, #20484): they run on a copy too, whatever the preference, since an answer from the
/// design as it was when asked has no order to keep. A reading
/// ([`solidcraft_engine::control_pending::command_reads_only`]) left on the window thread is
/// listed with why in `copy_read_audit_tests`: a new one is classed there or here.
const READ_ON_A_COPY: &[&str] = &[
    "annotation.graphics.read",
    "drawing.scene",
    "drawing.view.snapshot",
    "model.mesh",
    "model.edges",
    "model.faces",
    "model.select",
    "plugin.inspect",
    // Reads and parses a DXF or SolidCraft file from disk, which can be large.
    "frame.profile_file.inspect",
    // Compiles the package's component to check it: tens of seconds for a large importer.
    "plugin.check",
    "inspect.measure",
    "tolerance.study.simulate",
    "document.inspect",
    // The kernel's check of every body, then every edge against the faces it lies near.
    "inspect.check_body",
    "inspect.clearance",
    "inspect.free_occurrences",
    "inspect.holes",
    "inspect.interference",
    "inspect.socket_reach",
    "inspect.terminals",
    // Rebuilds the design once per value, 200 at most.
    "inspect.parameter_sweep",
    "inspect.parameter_variants",
    "inspect.sweep_clearance",
    // Every face against every other, on each body.
    "inspect.machinability",
    "inspect.undercuts",
    // The collisions of a motion study: the study plays on a copy, and the check of a slow pair
    // took the window thread minutes, so the window stopped answering and the app was closed
    // as not responding (#15333).
    "motion.interference",
    // Both solve every joint of the design and find each one's origins on its parts: 22 s on a
    // tab just opened, of a thousand joints and more among thousands of bodies.
    "joint.list",
    "joint.inspect",
    // Sweeps, joint limit searches, motion plots and cable route checks play on a copy too: the
    // same window-thread freeze as `motion.interference` when run live on a slow assembly.
    // `joint.sweep` with `apply: true` modifies the design, and runs here ([`copy_read_for`]).
    "joint.sweep",
    "joint.find_limits",
    "motion.plot",
    "route.check",
    // Physical properties of a component or placement: every body of every placement (#8706).
    "component.properties",
    "occurrence.properties",
    // Reads the design's parameters; a study may hold 64 measures over 256 variables.
    "tolerance.study.evaluate",
    // The mass, centre and inertia of every placement, and the centre of mass of every body:
    // up to a minute on an assembly of about a thousand bodies.
    "assembly.mass_properties",
    "inspect.center_of_mass",
    // Reads the links of every design under a folder, never the design open here: 14 to 21 s
    // on a large folder.
    "inspect.where_used",
    // The closest point on the body's exact faces, then the class, of each scanned point: up to
    // two million.
    "pointcloud.deviation",
    // The exact cut of bodies by planes, read from the session and the kernel only.
    "inspect.section.curves",
    // Meshes two bodies finely and cuts one from the other for each region that differs. Asked
    // to colour the faces it changes the design, and runs here ([`copy_read_for`]).
    "inspect.compare",
    // Exact point classification against a body, called again and again for many points.
    "inspect.classify_points",
    // The same classification, then the closest point on every face, for each point asked.
    "inspect.distance_to_body",
    // The nearest of every face to a point, then the values there.
    "inspect.value_at",
    // Every hole of every body, and the screws fitted in them.
    "inspect.hole_stacks",
    "inspect.fastener_rationalize",
    // Every face of every shown body, by default.
    "inspect.minimum_radius",
    // Every triangle of the shown bodies, projected.
    "inspect.silhouette",
    // The exact section of every shown body, by default.
    "inspect.section.measure",
    // Repairs a mesh as Convert Mesh would, to report what that comes to: seconds on a large scan.
    // After a design change in a batch it is no answer of the batch's start ([`reads_ahead`]): it
    // runs ahead with the changes ([`AHEAD_AREAS`]), and the window's run finds its report kept
    // (`Session::mesh_checks`).
    "mesh.check",
    // Builds the design up to the pick as a checkpoint has it.
    INSPECT_PICK,
    // Every kept measurement, 1,000 at most, each a measure of two faces, edges or bodies. The
    // copy shares what the design measured before.
    "measurement.list",
];

/// Reads a checkpoint, which a copy has only when it is given it ([`copy_session_for_read`]).
const INSPECT_PICK: &str = "timeline.inspect_pick";

/// Exports and readings computing at once on copies; more wait held until one ends.
pub(crate) const MAX_ANSWERING: usize = 4;
#[cfg(not(target_arch = "wasm32"))]
const MAX_FORM_VALIDATION_WAITING: usize = 256;

#[cfg(not(target_arch = "wasm32"))]
const FORM_VALIDATION: &str = "form.prototype.validate";

#[cfg(not(target_arch = "wasm32"))]
fn is_form_validation(req: &ControlRequest) -> bool {
    matches!(req.method.as_str(), "engine.execute" | "command")
        && req.params.get("command").or_else(|| req.params.get("id")).and_then(Value::as_str).and_then(spec_id) == Some(FORM_VALIDATION)
}

#[cfg(not(target_arch = "wasm32"))]
type FormInput = solidcraft_engine::forms_prototype::validation::Input;
#[cfg(not(target_arch = "wasm32"))]
type FormStamp = solidcraft_engine::forms_prototype::validation::Stamp;
#[cfg(not(target_arch = "wasm32"))]
type AnswerTask = Box<dyn FnOnce() -> Option<Value> + Send>;
#[cfg(not(target_arch = "wasm32"))]
type AnswerChannel = Option<Receiver<Option<Value>>>;

#[cfg(not(target_arch = "wasm32"))]
enum FormValidationSource {
    /// None pins the absence of a Form at receipt, rather than targeting a later one.
    Ready(Option<Arc<FormInput>>),
    Preparing(FormStamp),
}

/// Read requests waiting for their producer snapshot or a bounded answer slot.
/// A ready input stays pinned even if the live document changes afterwards.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct FormValidationRequest {
    req: ControlRequest,
    params: Value,
    level: solidcraft_engine::schema::ParamCheck,
    echo: Option<solidcraft_engine::schema::ParamCheck>,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    source: FormValidationSource,
}

#[cfg(not(target_arch = "wasm32"))]
fn validation_reply(result: solidcraft_engine::Result<Value>, echo: Option<solidcraft_engine::schema::ParamCheck>) -> Value {
    let mut reply = match result {
        Ok(value) => json!({"ok":true,"result":value}),
        Err(error) => json!({"ok":false,"error":error.to_string()}),
    };
    if let Some(level) = echo {
        reply["param_check"] = json!(level.name());
    }
    reply
}

#[cfg(not(target_arch = "wasm32"))]
fn validation_failed(req: &ControlRequest, echo: Option<solidcraft_engine::schema::ParamCheck>, message: impl Into<String>) {
    if req.refuse_cancelled_chat() {
        return;
    }
    let reply = if req.ticket.back() {
        validation_reply(Err(solidcraft_engine::EngineError::Other(message.into())), echo)
    } else {
        stopped_reply(FORM_VALIDATION, false)
    };
    let _ = req.reply.send(reply);
}

#[cfg(not(target_arch = "wasm32"))]
fn refuse_cancelled_validation(req: &ControlRequest) -> bool {
    if req.refuse_cancelled_chat() {
        return true;
    }
    if req.ticket.is_cancelled() {
        let _ = req.reply.send(stopped_reply(FORM_VALIDATION, false));
        return true;
    }
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn compute_validation(
    params: &Value,
    level: solidcraft_engine::schema::ParamCheck,
    echo: Option<solidcraft_engine::schema::ParamCheck>,
    input: Option<Arc<FormInput>>,
) -> Value {
    let result = solidcraft_engine::schema::run_read_query_checked(level, params, FORM_VALIDATION, || {
        // The refusal the command gives, in the same words (the command and the parameter named).
        let args: solidcraft_engine::schema::forms_prototype::Validate = solidcraft_engine::schema::check::read(FORM_VALIDATION, params)?;
        let input = input.ok_or_else(|| solidcraft_engine::EngineError::Other("create a Form first".into()))?;
        Ok(json!(input.check(&args)?))
    });
    validation_reply(result, echo)
}

/// How often a design change is computed again because the design changed under it before it
/// runs here anyway.
const MAX_TRIES: u8 = 3;

/// The command's own id (as registered), if it has one.
fn spec_id(command: &str) -> Option<&'static str> {
    solidcraft_engine::find_command(command).map(|c| c.id)
}

/// Whether `params` names a file or folder. `path` and `paths` do as text only
/// ([`lists_part_of_the_design`]).
fn names_a_file(params: &Value) -> bool {
    params.as_object().is_some_and(|o| o.iter().any(|(k, v)| NAMES_A_FILE.contains(&k.as_str()) && !lists_part_of_the_design(k, v)))
}

/// Whether the parameter `key` lists something of the design under a name files have too: `path`
/// as a list is the placement of an occurrence (its ids from the top) or the curves a sweep or a
/// pattern follows, `paths` as a list of lists several placements. A file's path is text, and
/// several files a list of texts. Taken for a file, a placement `path` kept its command, and the
/// steps after it in a batch, from being computed ahead.
fn lists_part_of_the_design(key: &str, value: &Value) -> bool {
    match key {
        "path" => value.is_array(),
        "paths" => value.as_array().is_some_and(|paths| !paths.is_empty() && paths.iter().all(Value::is_array)),
        _ => false,
    }
}

/// Can `command` be evaluated ahead on a copy of the session with no effect outside it?
pub(crate) fn computes_ahead(command: &str, params: &Value) -> bool {
    let Some(id) = spec_id(command) else { return false };
    // Break Link reads linked `.sc` files relative to `session.path` and replaces the import with
    // their full history via `accept_computed`. Running it through `Work::Ahead` only warmed
    // `KeptResults` on a pathless scratch copy and re-ran `bring_history` synchronously on the
    // window thread (#35347); it uses its own off-thread transaction worker (`Work::BreakLink`).
    if id == "component.break_link" {
        return false;
    }
    // A checkpoint restored is evaluated ahead too (the copy takes it, `Session::ahead_for`); one
    // only forgotten evaluates nothing.
    if matches!(id, "edit.undo" | "edit.redo") || (id == "edit.restore_checkpoint" && params.get("forget").and_then(Value::as_bool) != Some(true)) {
        return true;
    }
    // What they measure is kept in a cache the copy shares, so the window's run finds it there.
    // The rest of the area measures nothing, or answers from the copy ([`READ_ON_A_COPY`]).
    if matches!(id, "measurement.add" | "measurement.edit") {
        return true;
    }
    let area = id.split('.').next().unwrap_or_default();
    AHEAD_AREAS.contains(&area)
        && !["export", "import", "save", "library"].iter().any(|w| id.contains(w))
        && (!names_a_file(params) || only_reads_a_design(id, params))
}

/// An `engine.execute` / `command` request for `component.break_link`: returns its validated
/// parameters object so it executes whole on a worker with the design's `path` and lands via
/// `accept_commands` without re-running `bring_history` on the window thread (#35347).
fn break_link_request(req: &ControlRequest) -> Option<Value> {
    if !matches!(req.method.as_str(), "engine.execute" | "command") {
        return None;
    }
    let (command, _) = executed(&req.params)?;
    if spec_id(command) != Some("component.break_link") {
        return None;
    }
    crate::control_params::parse::<crate::control_params::Execute>(&req.params).ok().map(crate::control_params::Execute::params)
}

/// The command an `engine.execute` request (its `params`) runs and its parameters.
fn executed(params: &Value) -> Option<(&str, Value)> {
    let command = params.get("command").or_else(|| params.get("id")).and_then(Value::as_str)?;
    Some((command, params.get("params").cloned().filter(|v| !v.is_null()).unwrap_or(json!({}))))
}

fn writes_on_a_copy(id: &str, params: &Value) -> bool {
    ANSWERED_ON_A_COPY.contains(&id) || (id == "inspect.parameter_variants" && params.get("export").is_some_and(|v| !v.is_null()))
}

/// A request that only reads design data or an inert package and can take long ([`READ_ON_A_COPY`]): an
/// `engine.execute` of such a command, or the `document.inspect` method. The command and its
/// parameters.
fn reading(req: &ControlRequest) -> Option<(&'static str, Value)> {
    match req.method.as_str() {
        "document.inspect" => Some(("document.inspect", req.params.clone())),
        "engine.execute" | "command" => {
            let (command, params) = executed(&req.params)?;
            spec_id(command).filter(|id| READ_ON_A_COPY.contains(id) && !writes_on_a_copy(id, &params)).map(|id| (id, params))
        }
        _ => None,
    }
}

fn colours_faces(id: &str, params: &Value) -> bool {
    id == "inspect.compare" && params.get("color").is_some_and(|c| !matches!(c, Value::Null | Value::Bool(false)))
}

fn applies_sweep(id: &str, params: &Value) -> bool {
    id == "joint.sweep" && params.get("apply").and_then(Value::as_bool) == Some(true)
}

fn changes_copy_read(id: &str, params: &Value) -> bool {
    colours_faces(id, params) || applies_sweep(id, params)
}

/// A read-only command that can run on a copy right now for `session` (`drawing.scene` on an
/// automatic drawing settles the live sheet cache, so deferred drawings stay on the window thread).
pub(crate) fn copy_read_for(session: &solidcraft_engine::Session, req: &ControlRequest) -> Option<(&'static str, Value)> {
    let (id, params) = reading(req)?;
    if id == "drawing.scene" && !session.drawing("drawing.scene").is_ok_and(|d| d.updates == solidcraft_engine::doc::drawing::Updates::Automatic) {
        return None;
    }
    // Colouring the regions' faces or applying a joint sweep is an undo step: it must land in the
    // window's design.
    if changes_copy_read(id, &params) {
        return None;
    }
    Some((id, params))
}

/// An export answered on a copy ([`writes_on_a_copy`]): the command and its parameters.
fn exporting(req: &ControlRequest) -> Option<(&'static str, Value)> {
    if !matches!(req.method.as_str(), "engine.execute" | "command") {
        return None;
    }
    let (command, params) = executed(&req.params)?;
    spec_id(command).filter(|id| writes_on_a_copy(id, &params)).map(|id| (id, params))
}

/// The session `uid` of a running `file.copy` job, if `job` is one.
pub(crate) fn file_copy_uid(job: &ControlJob) -> Option<u64> {
    match job.work {
        Work::Answer { file_copy_uid, .. } => file_copy_uid,
        _ => None,
    }
}

/// Whether `req` waits for a `file.copy` sent before it to the design `uid`, whose running copy
/// uids are `copy_uids`: it may write, move or remove a design file, or is a copy itself. A design
/// copied and then saved is copied as it was before that save, even after a tab switch.
pub(crate) fn waits_for_a_file_copy(req: &ControlRequest, uid: u64, copy_uids: impl IntoIterator<Item = u64>) -> bool {
    if !copy_uids.into_iter().any(|u| u == uid) {
        return false;
    }
    let writes = |command: &str, params: &Value| {
        let Some(id) = spec_id(command) else { return false };
        matches!(id, "assembly.propagate" | "component.extract" | "component.finish_edit" | "file.copy" | "file.move" | "file.trash")
            || id.starts_with("component.save")
            || (!ANSWERED_ON_A_COPY.contains(&id)
                && solidcraft_engine::control_pending::command_effect(id, params) == solidcraft_control::Effect::WritesFile)
    };
    match req.method.as_str() {
        "engine.execute" | "command" => executed(&req.params).is_some_and(|(command, params)| writes(command, &params)),
        "engine.batch" | "engine.script" => batch_runs(&req.params).iter().flatten().any(|(command, params)| writes(command, params)),
        _ => false,
    }
}

/// Whether `req` runs on a copy of `session` when an answering place is free: a reading, or an
/// export when `exports` (the `agent_off_thread` preference).
fn answered_on_a_copy(session: &solidcraft_engine::Session, req: &ControlRequest, exports: bool) -> bool {
    copy_read_for(session, req).is_some() || (exports && exporting(req).is_some())
}

pub(crate) fn copy_session_for_read(session: &solidcraft_engine::Session, id: &'static str, params: &Value) -> solidcraft_engine::Session {
    let mut copy = if id == "drawing.scene" { session.scratch_as_shown() } else { session.scratch() };
    // Where the parts show now: these read the bodies in place.
    if matches!(
        id,
        "model.edges"
            | "model.faces"
            | "model.select"
            | "inspect.measure"
            | "inspect.check_body"
            | "inspect.machinability"
            | "inspect.undercuts"
            | "inspect.center_of_mass"
            | "assembly.mass_properties"
            | "inspect.compare"
            | "inspect.classify_points"
            | "inspect.value_at"
            | "inspect.hole_stacks"
            | "inspect.fastener_rationalize"
            | "inspect.minimum_radius"
            | "inspect.silhouette"
            | "inspect.section.curves"
            | "inspect.section.measure"
            | "pointcloud.deviation"
            | "measurement.list"
    ) {
        copy.pending_poses.clone_from(&session.pending_poses);
        copy.drag_preview.clone_from(&session.drag_preview);
    }
    // Point measurements default to the active analysis settings, even off the window thread.
    if id == "inspect.value_at" {
        copy.analysis = session.analysis;
    }
    // It measures cut faces of the section on show.
    if id == "inspect.measure" {
        copy.cut_as(session);
    }
    if id == INSPECT_PICK {
        copy.checkpoints_as(session, &[(id.to_owned(), params.clone())]);
    }
    copy
}

/// Answer the requests at the front of `held` that their client cancelled while they waited, so
/// none of them keeps the requests behind it waiting. Whether it answered any.
pub(crate) fn answer_cancelled_fronts(held: &mut std::collections::VecDeque<ControlRequest>) -> bool {
    let mut answered = false;
    while held.front().is_some_and(|r| r.ticket.is_cancelled()) {
        if let Some(req) = held.pop_front() {
            let _ = req.reply.send(cancelled_reply(&req.method));
            answered = true;
        }
    }
    answered
}

/// Whether a batch step runs on a copy as it runs here: a design change computed ahead
/// ([`computes_ahead`]) other than a history step (a copy has none), a sketch step (the window
/// picks its view) or playback, or a reading answered on a copy when sent alone
/// ([`READ_ON_A_COPY`]) other than those that read the history, a drawing's live sheet or a
/// plugin package. Break Link, which only reads files, from the design's folder as the copy knows
/// it. Nothing else that writes a file, names one or follows the design's links: a copy has no file
/// of its own, so it would resolve them elsewhere.
fn runs_on_a_copy(command: &str, params: &Value) -> bool {
    let Some(id) = spec_id(command) else { return false };
    if id == "component.break_link" {
        return true;
    }
    // A dry run's copy has no checkpoints.
    if id == INSPECT_PICK {
        return false;
    }
    if names_a_file(params) || matches!(id, "component.update_links" | "component.relink" | "component.insert_design") {
        return false;
    }
    let changes = computes_ahead(command, params) && !id.starts_with("edit.") && !id.starts_with("sketch.") && id != "timeline.play";
    let reads = READ_ON_A_COPY.contains(&id)
        && !matches!(id, "document.inspect" | "drawing.scene" | "drawing.view.snapshot" | "plugin.inspect" | "plugin.check");
    (changes || reads)
        && !ANSWERED_ON_A_COPY.contains(&id)
        && solidcraft_engine::control_pending::command_effect(id, params) != solidcraft_control::Effect::WritesFile
}

/// The batch of a request whose client throws away what it changes (`discard: true`, a dry run),
/// when every step runs on a copy as it runs here ([`runs_on_a_copy`]) and no run of consecutive
/// `timeline.edit` steps defers its refreshes on the window (`defers_to_next_edit`): it is
/// answered whole from a copy, so the window's design is never changed, restored or evaluated
/// again for it. `None`: it runs here, as before.
fn discarded_batch(session: &solidcraft_engine::Session, req: &ControlRequest) -> Option<crate::control_params::Batch> {
    if req.method != "engine.batch" || req.params.get("discard").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    // Parts shown where they do not stand, an open sketch, a Form or a design still rebuilding:
    // the window's run reads them, a copy does not.
    if session.pending_poses.is_some()
        || session.drag_preview.is_some()
        || session.active_sketch.is_some()
        || session.forms_prototype.is_some()
        || session.provisional
    {
        return None;
    }
    let q: crate::control_params::Batch = crate::control_params::parse(&req.params).ok()?;
    let defers_edits = (q.coalesce_edits || (q.rollback && crate::control::defer_edit_runs()))
        && (0..q.commands.len()).any(|i| crate::control::defers_to_next_edit(&q.commands, i, q.coalesce_edits));
    let copied = !defers_edits
        && q.commands.len() <= crate::control::MAX_BATCH
        && crate::control::batch_refusal(&q.commands).is_none()
        && batch_runs(&req.params).into_iter().all(|run| run.is_some_and(|(command, params)| runs_on_a_copy(&command, &params)));
    copied.then_some(q)
}

fn requeue_held(held: &mut std::collections::VecDeque<ControlRequest>, req: ControlRequest) {
    req.ticket.computing(false);
    if req.ticket.wait_again() {
        req.started.store(false, Ordering::Relaxed);
        held.push_back(req);
    } else {
        let _ = req.reply.send(cancelled_reply(&req.method));
    }
}

/// Engine commands that only read the design or the open documents.
/// Commands that mutate session/view state (`inspect.interference` via `exclude_pairs`,
/// `inspect.thickness`, `inspect.draft`, `inspect.curvature_comb`, `inspect.curvature_map`,
/// `inspect.compare` with `color`), write files (`inspect.compare_picture`), scan disk
/// (`inspect.where_used`), or run heavy geometry checks with caches (`inspect.clearance`) are
/// intentionally excluded.
const READ_ONLY_COMMANDS: &[&str] = &[
    "document.inspect",
    "document.list",
    "document.revision",
    "document.selection",
    "doc.info",
    "engine.commands",
    "engine.describe",
    "annotation.graphics.read",
    "body.list",
    "body.topology",
    "browser.find",
    "component.list",
    "component.links",
    "feature.list",
    "timeline.list",
    "timeline.inspect",
    "parameter.list",
    "parameters.list",
    "material.list",
    "material.inspect",
    "joint.list",
    "joint.inspect",
    "configuration.list",
    "view.list",
    "inspect.measure",
    "model.body_features",
    "model.edges",
    "model.faces",
    "model.select",
    "model.threads",
    "sketch.inspect",
];

/// Metadata/status/catalog commands whose replies do not depend on the active design's evaluated
/// geometry, so they still answer immediately while an in-place reload (`UpdateLinks` /
/// `ReloadCloud`) updates the active tab.
const METADATA_ONLY_COMMANDS: &[&str] = &["document.list", "document.revision", "document.selection", "engine.commands", "engine.describe"];

fn is_in_command_list(command: &str, list: &[&str]) -> bool {
    let trimmed = command.trim();
    list.iter().any(|candidate| candidate.eq_ignore_ascii_case(trimmed)) || spec_id(trimmed).is_some_and(|id| list.contains(&id))
}

/// Pure read-only control/engine requests that do not mutate design state and must not stall
/// behind a loading document (`doc.open new_tab`) or queued edit.
pub(crate) fn is_read_only_request(req: &ControlRequest) -> bool {
    match req.method.as_str() {
        "document.inspect" | "document.revision" | "document.selection" | "ui.help" | "mcp.options" | "engine.commands" | "engine.describe" => true,
        "ui.documents" => req.params.get("action").is_none_or(|a| a.is_null() || a.as_str() == Some("list")),
        "engine.execute" | "command" => executed(&req.params).is_some_and(|(command, _)| {
            // Read-only commands match by name first: some (`body.list`) are not engine specs.
            // Anything else the engine does not know, such as a namespaced plugin command that
            // later runs as `plugin.run`, may change the design, so it waits like any change.
            is_in_command_list(command, READ_ONLY_COMMANDS)
        }),
        _ => false,
    }
}

/// Whether a read-only request inspects the active design's contents or geometry (as opposed to
/// tab/status/catalog metadata) and should wait for an in-place link or cloud reload on the active
/// tab before reading.
pub(crate) fn reads_design_contents(req: &ControlRequest) -> bool {
    match req.method.as_str() {
        "document.inspect" => true,
        "engine.execute" | "command" => executed(&req.params)
            .is_some_and(|(command, _)| is_in_command_list(command, READ_ONLY_COMMANDS) && !is_in_command_list(command, METADATA_ONLY_COMMANDS)),
        _ => false,
    }
}

/// An `engine.execute` of `document.list`, in any spelling the engine takes: it only reads which
/// designs are open, so it answers while a file loads or a save is written, and while the checks
/// of the user's last edit run (`SolveApp::control_checks_wait`).
pub(crate) fn lists_designs(req: &ControlRequest) -> bool {
    matches!(req.method.as_str(), "engine.execute" | "command")
        && executed(&req.params).and_then(|(command, _)| spec_id(command)) == Some("document.list")
}

/// Requests that change the design: they wait while one computes.
pub(crate) fn changes_the_design(method: &str) -> bool {
    matches!(
        method,
        "engine.execute"
            | "command"
            | "engine.script"
            | "engine.batch"
            | "document.import"
            | "document.saved"
            | "document.close"
            | crate::control_joint_drive::METHOD
    )
}

/// Whether `req` is a standalone `edit.restore_checkpoint` that restores state (not `forget: true`),
/// which can change a tab's document links or `document_id`.
fn is_restore_checkpoint_restore(req: &ControlRequest) -> bool {
    matches!(req.method.as_str(), "engine.execute" | "command")
        && executed(&req.params).is_some_and(|(command, params)| {
            spec_id(command) == Some("edit.restore_checkpoint") && params.get("forget").and_then(Value::as_bool) != Some(true)
        })
}

/// Whether `doc` is the design `session` shows, as it is or edited since (an undo step away).
fn shows_design(session: &solidcraft_engine::Session, doc: &Arc<solidcraft_engine::doc::Document>) -> bool {
    Arc::ptr_eq(&session.doc, doc) || session.undo.iter().chain(&session.redo).any(|snap| Arc::ptr_eq(&snap.doc, doc))
}

/// Whether `req` changes an open design: once a quit is chosen ([`crate::SolveApp::quit_under_way`])
/// it would be lost, so it is answered with [`closing`].
pub(crate) fn lost_by_a_quit(req: &ControlRequest) -> bool {
    crate::SolveApp::is_mutating_existing_tab(req) || is_restore_checkpoint_restore(req)
}

/// The reply to a request a chosen quit refuses ([`lost_by_a_quit`]).
pub(crate) fn closing() -> Value {
    json!({"ok": false, "error": CLOSING})
}

const CLOSING: &str = "SolidCraft is closing: it takes no more changes";

/// The reply to a request whose design left the window while it computed.
pub(crate) fn design_replaced(label: &str) -> Value {
    design_replaced_for(label, false)
}

fn design_replaced_for(label: &str, writes_file: bool) -> Value {
    let error = if writes_file {
        format!(
            "the design was replaced (another tab, or a file opened) while `{label}` computed; nothing was applied, but its file may still be written"
        )
    } else {
        format!("the design was replaced (another tab, or a file opened) while `{label}` computed; nothing was applied")
    };
    json!({"ok": false, "error": error})
}

/// Reply when the built-in Assistant's turn is stopped after a file-writing job has already
/// started computing off the window thread (unlike a still-queued request, its file may already be
/// written or in progress).
fn cancelled_started_chat_reply(label: &str) -> Value {
    json!({
        "ok": false,
        "stopped": true,
        "error": format!("stopped: `{label}` was interrupted because the agent chat turn ended or its document tab was left; the design is unchanged, but its file may still be written"),
    })
}

/// The design `work` computes for, when it is bound to a specific document snapshot.
fn work_doc(work: &Work) -> Option<&Arc<solidcraft_engine::doc::Document>> {
    match work {
        Work::Ahead { doc, .. } | Work::BreakLink { doc, .. } | Work::BackgroundSketchBatch { doc, .. } => Some(doc),
        #[cfg(not(target_arch = "wasm32"))]
        Work::RestoreCheckpoint { doc, .. } => Some(doc),
        #[cfg(not(target_arch = "wasm32"))]
        Work::ExtractComponent { doc, .. } => Some(doc),
        _ => None,
    }
}

/// Whether `work` targets a document that has left `session`.
fn work_left(session: &solidcraft_engine::Session, work: &Work) -> bool {
    work_doc(work).is_some_and(|doc| !shows_design(session, doc))
}

/// Whether stopping `work` may still leave a file written by its worker thread.
fn work_writes_file(work: &Work) -> bool {
    match work {
        Work::Plugin { .. } | Work::Answer { writes_file: true, .. } => true,
        #[cfg(not(target_arch = "wasm32"))]
        Work::ExtractComponent { .. } => true,
        _ => false,
    }
}

/// What a request computes off the window thread.
enum Work {
    /// Evaluated ahead: once in, the request runs here. `doc` and `revision` are the design it
    /// was computed for.
    /// `answers`: those of the readings a batch starts with, answered ahead ([`reads_ahead`]).
    /// `together`: a run of sketch moves was evaluated once, so the designs between its moves are
    /// not there ([`skips_moves`]).
    Ahead {
        commands: Vec<(String, Value)>,
        doc: Arc<solidcraft_engine::doc::Document>,
        revision: u64,
        tries: u8,
        kept: Arc<KeptResults>,
        evaluated: ComputedModel,
        answers: Option<Arc<ReadAnswers>>,
        together: bool,
    },
    /// Run on a copy; the reply comes from there. `file_copy_uid` keeps the originating design's
    /// `Session::uid` for `file.copy` so its ordering barrier follows the design across tab switches.
    Answer { inspection: Option<(u64, usize)>, writes_file: bool, file_copy_uid: Option<u64> },
    /// Read an immutable Form input. A cancelled read keeps its slot until the worker drains.
    #[cfg(not(target_arch = "wasm32"))]
    FormValidation { replied: bool },
    /// `edit.restore_checkpoint` evaluated completely on a scratch copy off the window thread so
    /// the window thread adopts the restored session without re-running `refresh()`.
    #[cfg(not(target_arch = "wasm32"))]
    RestoreCheckpoint {
        prepared: Receiver<Result<(solidcraft_engine::Session, Value), String>>,
        params: Value,
        checkpoint_id: u64,
        doc: Arc<solidcraft_engine::doc::Document>,
        revision: u64,
        checkpoint_ids: Vec<u64>,
        next_checkpoint: u64,
        tries: u8,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        param_warnings: Vec<String>,
        progress: Arc<Progress>,
    },
    /// `component.extract` computed on a scratch copy off the window thread. Never re-run after
    /// launch because the worker writes the extracted design file on disk.
    #[cfg(not(target_arch = "wasm32"))]
    ExtractComponent {
        prepared: Receiver<Result<(solidcraft_engine::Session, Value), String>>,
        params: Value,
        doc: Arc<solidcraft_engine::doc::Document>,
        revision: u64,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        param_warnings: Vec<String>,
        progress: Arc<Progress>,
    },
    /// `component.break_link` executes whole on a worker with the design's `path` and folder scope,
    /// then lands via `accept_commands` once checked against the live session (#35347).
    BreakLink {
        prepared: Receiver<solidcraft_engine::Result<solidcraft_engine::ComputedCommands>>,
        params: Value,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        doc: Arc<solidcraft_engine::doc::Document>,
        revision: u64,
        undo_len: usize,
        path: Option<String>,
        tries: u8,
        progress: Arc<Progress>,
    },
    /// A background-tab `engine.batch` that draws or edits a sketch and finishes it
    /// (`sketch.create` or `sketch.edit ... sketch.finish`), evaluated whole on a worker and adopted on the window thread via `accept_commands`.
    BackgroundSketchBatch {
        prepared: Receiver<solidcraft_engine::ComputedBatch>,
        batch: crate::control_params::Batch,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        doc: Arc<solidcraft_engine::doc::Document>,
        revision: u64,
        undo_len: usize,
        path: Option<String>,
        tries: u8,
        progress: Arc<Progress>,
    },
    /// External code executes once on its worker. Stale/cancelled results are discarded.
    Plugin {
        prepared: Receiver<Result<solidcraft_engine::ComputedCommands, PluginRunError>>,
        disabled: std::collections::BTreeSet<String>,
        grants: std::collections::BTreeMap<String, solidcraft_engine::plugin::Grants>,
        limits: solidcraft_engine::plugin::HostLimits,
        level: Option<solidcraft_engine::schema::ParamCheck>,
        /// What the plugin reports as it runs (`control.progress`): its step and how far, in per cent.
        progress: Arc<Progress>,
        /// The plugin's name and the entry's, for the operations panel.
        names: (String, String),
    },
}

/// Error returned by a plugin worker: carries the formatted message alongside any structured
/// refusal (`invalid-input` or `unsupported`) so callers can distinguish a normal refusal from a
/// plugin crash or unexpected failure (#29069).
struct PluginRunError {
    text: String,
    refusal: Option<Value>,
    /// The worker refused the run because the design moved on (`expected`, `actual`): the reply
    /// says `stale_revision`, and the plugin's last failure stays as it was (#30451).
    stale: Option<(solidcraft_engine::plugin::DesignToken, solidcraft_engine::plugin::DesignToken)>,
}

fn plugin_run_error(error: solidcraft_engine::EngineError) -> PluginRunError {
    let refusal = plugin_error_value(&error);
    let stale = match error.host_error() {
        Some(solidcraft_engine::plugin::HostError::StaleRevision { expected, actual }) => Some((expected.clone(), actual.clone())),
        _ => None,
    };
    PluginRunError { text: error.to_string(), refusal, stale }
}

fn plugin_error_value(error: &solidcraft_engine::EngineError) -> Option<Value> {
    let solidcraft_engine::EngineError::PluginFailed(failure) = error else { return None };
    match &failure.error {
        solidcraft_engine::plugin::HostError::InvalidInput { field, reason } => {
            Some(json!({"kind": "invalid_input", "plugin": failure.plugin, "field": field, "reason": reason}))
        }
        solidcraft_engine::plugin::HostError::Unsupported { reason } => {
            Some(json!({"kind": "unsupported", "plugin": failure.plugin, "reason": reason}))
        }
        _ => None,
    }
}

/// A control request computing off the window thread.
pub struct ControlJob {
    req: ControlRequest,
    work: Work,
    /// The worker's result: `Some` reply for [`Work::Answer`].
    pub(crate) done: Receiver<Option<Value>>,
    /// When it was asked for (ms).
    pub(crate) started: f64,
    /// The command, as the toolbar names it.
    pub(crate) label: String,
    /// How far it has got (evaluated ahead).
    steps: Option<Arc<Steps>>,
}

/// Which foreground job queue owns a control request: external/shared MCP (`App`) or per-tab
/// Assistant (`Chat`, which moves with its tab on switch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JobTarget {
    App,
    Chat,
}

impl ControlJob {
    /// Stop a reviewed edit that the Assistant already handed to the background worker.
    pub(crate) fn cancel_reviewed_edit(&self) {
        if self.req.design_guard.is_some() {
            self.req.ticket.cancel();
        }
    }

    fn poll(&self) -> Option<Option<Value>> {
        match self.done.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Disconnected) => Some(None),
            Err(TryRecvError::Empty) => None,
        }
    }

    /// Promote an in-flight cursor `Ahead` evaluation into a standalone `ControlJob` when its
    /// owning tab moves to the background.
    pub(crate) fn from_ahead(req: ControlRequest, ahead: Ahead) -> Self {
        ControlJob {
            req,
            work: Work::Ahead {
                commands: ahead.commands,
                doc: ahead.doc,
                revision: ahead.revision,
                tries: ahead.tries,
                kept: ahead.kept,
                evaluated: ahead.evaluated,
                answers: ahead.answers,
                together: ahead.together,
            },
            done: ahead.done,
            started: ahead.started,
            label: ahead.label,
            steps: Some(ahead.steps),
        }
    }

    fn cancel_progress(&self) {
        if let Some(steps) = &self.steps {
            steps.progress.cancel();
        }
        match &self.work {
            Work::Plugin { progress, .. } | Work::BreakLink { progress, .. } | Work::BackgroundSketchBatch { progress, .. } => progress.cancel(),
            #[cfg(not(target_arch = "wasm32"))]
            Work::ExtractComponent { progress, .. } => progress.cancel(),
            #[cfg(not(target_arch = "wasm32"))]
            Work::RestoreCheckpoint { progress, .. } => progress.cancel(),
            _ => {}
        }
    }

    /// Return this job's request to a held queue if it was not cancelled meanwhile.
    pub(crate) fn into_requeued_request(self) -> Option<ControlRequest> {
        self.cancel_progress();
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(&self.work, Work::ExtractComponent { .. }) {
            let _ = self.req.reply.send(stopped_reply(&self.label, true));
            return None;
        }
        if self.req.ticket.wait_again() {
            self.req.started.store(false, Ordering::Relaxed);
            Some(self.req)
        } else {
            let writes_file = work_writes_file(&self.work);
            let _ = self.req.reply.send(stopped_reply(&self.label, writes_file));
            None
        }
    }

    /// Stop the worker and refuse the request when its owning tab closes or is replaced.
    pub(crate) fn is_chat(&self) -> bool {
        self.req.chat_turn.is_some()
    }

    pub(crate) fn cancel_for_close(self) {
        self.req.ticket.stop();
        self.cancel_progress();
        let writes_file = cfg!(not(target_arch = "wasm32")) && work_writes_file(&self.work);
        let reply = if self.req.chat_turn.is_some() {
            if writes_file { cancelled_started_chat_reply(&self.label) } else { crate::control::cancelled_chat_response() }
        } else if writes_file {
            json!({"ok": false, "error": "the design tab was closed; its file may still be written"})
        } else {
            json!({"ok": false, "error": "the design tab was closed"})
        };
        let _ = self.req.reply.send(reply);
    }

    /// The owning tab's revision moved from `before` to `after` only because the view refreshed on
    /// tab switch: keep an in-flight `Ahead`, `BreakLink`, `BackgroundSketchBatch` or `RestoreCheckpoint` job aligned
    /// with the new view revision.
    pub(crate) fn view_changed(&mut self, before: u64, after: u64) {
        match &mut self.work {
            Work::Ahead { revision, answers, .. } if *revision == before => {
                *revision = after;
                if let Some(answers) = answers {
                    let _ = answers.revision.compare_exchange(before, after, Ordering::Relaxed, Ordering::Relaxed);
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Work::ExtractComponent { revision, .. } if *revision == before => {
                *revision = after;
            }
            Work::BreakLink { revision, .. } | Work::BackgroundSketchBatch { revision, .. } if *revision == before => {
                *revision = after;
            }
            #[cfg(not(target_arch = "wasm32"))]
            Work::RestoreCheckpoint { revision, .. } if *revision == before => {
                *revision = after;
            }
            _ => {}
        }
    }
}

/// Most steps still to come that the agent row's tooltip lists: a 100-step batch must not fill
/// the screen.
pub(crate) const MAX_NEXT_SHOWN: usize = 12;

/// A plugin run's names in the operations panel: the plugin's and the entry's, from the dialog that
/// runs it, else the plugin's folder and the entry as the request names them (an agent's run).
fn plugin_names(app: &SolveApp, params: &Value) -> (String, String) {
    let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
    let entry = params.get("entry").and_then(Value::as_str).unwrap_or_default();
    if let Some(dialog) = app.plugin_menu.dialogs.iter().find(|d| d.plugin.path == path && d.entry == entry) {
        return (dialog.plugin.name.clone(), dialog.label.clone());
    }
    let folder = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    (folder, entry.to_string())
}

/// "Gears: Pocket", with the step the plugin reports ("Gears: Pocket, roughing"). A plugin with
/// one command titles it with the plugin's own name: that name is said once.
fn plugin_label((plugin, entry): &(String, String), step: Option<&str>) -> String {
    let step = step.map(str::trim).filter(|s| !s.is_empty());
    match step {
        _ if entry.is_empty() || entry == plugin => match step {
            Some(step) => tr!("operations.plugin_job", plugin = plugin, entry = step),
            None => plugin.clone(),
        },
        Some(step) => tr!("operations.plugin_job_step", plugin = plugin, entry = entry, step = step),
        None => tr!("operations.plugin_job", plugin = plugin, entry = entry),
    }
}

fn label(app: &SolveApp, command: &str) -> String {
    label_for(&app.preferences.language, command)
}

fn label_for(language: &str, command: &str) -> String {
    crate::agent_label::name_in(solidcraft_ui_text::Locale::for_language(language), command)
}

/// Run `f` on a worker thread (with the request's folder scope, stopping early once `progress`
/// is cancelled), answering on the returned channel. `None` without threads (the web).
pub(crate) fn spawn<T: Send + 'static>(
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    progress: Arc<Progress>,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<Receiver<T>> {
    let (tx, rx) = std::sync::mpsc::channel();
    solidcraft_engine::kernel::kernel_thread("agent")
        .spawn(move || {
            let r = solidcraft_engine::io::vfs::scoped(scope, || solidcraft_engine::doc::progress::watch(progress, f));
            let _ = tx.send(r);
        })
        .ok()?;
    Some(rx)
}

/// How far a request evaluating ahead has got: the step running (from 1) of how many, and
/// each step's command as the toolbar names it.
pub(crate) struct Steps {
    now: AtomicUsize,
    /// The commands done before those `now` counts: a batch's readings answered ahead, before
    /// its design changes are evaluated ([`reads_ahead`]).
    before: AtomicUsize,
    /// Every step of the request (a batch's steps, also those not computed ahead), for the
    /// command running and the list of what is still to come.
    labels: Vec<String>,
    /// Where each command computed ahead is in `labels`: a batch passes over the steps that
    /// leave the design as it is ([`batch_ahead`]).
    at: Vec<usize>,
    total: usize,
    /// The evaluation's progress inside the step it is on, and its Cancel: Stop stops it at its
    /// next feature rather than leaving it to compute unseen.
    pub(crate) progress: Arc<solidcraft_engine::doc::progress::Progress>,
}

impl Steps {
    #[cfg(test)]
    fn new(app: &SolveApp, request: &Value, commands: &[(String, Value)]) -> Arc<Steps> {
        Self::new_for(&app.preferences.language, request, commands, 0)
    }

    /// `reads`: how many readings a batch starts with are answered ahead before `commands`
    /// ([`reads_ahead`]).
    fn new_for(language: &str, request: &Value, commands: &[(String, Value)], reads: usize) -> Arc<Steps> {
        let computed = reads + commands.len();
        // A batch counts all its steps, also those after the ones computed ahead.
        let total = request_steps(request).map_or(computed, Vec::len).max(computed);
        // Only as many as it computes ahead: a batch with `timings` computes none after its readings.
        let ahead = batch_ahead(request).into_iter().map(|(i, _)| i).filter(|i| *i >= reads).take(commands.len());
        let at: Vec<usize> = (0..reads).chain(ahead).collect();
        let (labels, at) = if !at.is_empty() && at.len() == computed {
            (batch_runs(request).into_iter().flatten().map(|(c, _)| label_for(language, &c)).collect(), at)
        } else {
            (commands.iter().map(|(c, _)| label_for(language, c)).collect(), (0..commands.len()).collect())
        };
        Arc::new(Steps { now: AtomicUsize::new(0), before: AtomicUsize::new(0), labels, at, total, progress: Default::default() })
    }

    /// What the chip says: the command running, and in a batch which step it is
    /// (`3/21 · Extrude`).
    pub(crate) fn shown(&self) -> String {
        let (done, total) = self.counts();
        let label = self.current();
        if total > 1 { format!("{}/{total} · {label}", done + 1) } else { label }
    }

    /// Where the command running is in `labels` (from 0).
    fn running(&self) -> usize {
        let now = (self.before.load(Ordering::Relaxed) + self.now.load(Ordering::Relaxed)).max(1);
        self.at.get(now - 1).or(self.at.last()).copied().unwrap_or_default()
    }

    /// The command running, as the toolbar names it.
    pub(crate) fn current(&self) -> String {
        self.labels.get(self.running()).or(self.labels.last()).cloned().unwrap_or_default()
    }

    /// The steps still to come, as (index, command), after the one running.
    pub(crate) fn upcoming(&self) -> impl Iterator<Item = (usize, &str)> {
        self.labels.iter().enumerate().skip(self.running() + 1).map(|(i, l)| (i, l.as_str()))
    }

    /// Steps done (the one running not yet) and how many there are.
    pub(crate) fn counts(&self) -> (usize, usize) {
        (self.running().min(self.total), self.total)
    }
}

/// An evaluation ahead: its worker's channel, what it keeps, how far it has got, and the answers
/// of the readings it computed ([`reads_ahead`]).
type ComputedModel = Arc<std::sync::Mutex<Option<solidcraft_engine::Evaluated>>>;
type Evaluation = (Receiver<Option<Value>>, Arc<KeptResults>, Arc<Steps>, Option<Arc<ReadAnswers>>, ComputedModel);

/// Evaluate `commands` ahead on a copy of the session, on a worker (with the folder scope
/// `request` names, stopping early once `ticket` is cancelled). What it computes is kept for the
/// run here. The readings `reads` a batch starts with are answered first, on a copy of their own
/// ([`reads_ahead`]): what they answer comes back too. `shown`: `session` is the window's shown
/// design, not a background tab's ([`leaves_moves_together`]).
#[allow(clippy::too_many_arguments)]
fn evaluate_ahead_for(
    session: &solidcraft_engine::Session,
    language: &str,
    method: &str,
    request: &Value,
    in_chat_turn: bool,
    ticket: &Ticket,
    commands: Vec<(String, Value)>,
    reads: Vec<(String, Value)>,
    shown: bool,
) -> Option<Evaluation> {
    let scope = crate::control::request_scope_for_request(session, method, request, in_chat_turn).ok()?;
    let ahead = if commands.is_empty() {
        session.ahead()
    } else {
        let deferred = deferred_ahead_steps(method, request, &commands, reads.len(), shown);
        session.ahead_for_batch(&commands, rolls_back(method, request), checkpoints_before(request, &commands)).with_deferred_steps(deferred)
    };
    let kept = ahead.kept();
    let steps = Steps::new_for(language, request, &commands, reads.len());
    let counting = steps.clone();
    let answers = (!reads.is_empty()).then(|| Arc::new(ReadAnswers::new(session, batch_timed(request))));
    // As a reading sent alone is answered (`answer_on_a_copy_into`): on a copy, checked at the
    // request's own level.
    let reading = answers.clone().map(|answers| {
        let mut copy = session.scratch();
        copy.cut_as(session);
        copy.analysis = session.analysis;
        copy.checkpoints_as(session, &reads);
        if let Ok(Some(level)) = crate::control::request_param_check(method, request) {
            copy.param_check = level;
        }
        (answers, copy, reads)
    });
    let evaluated = ComputedModel::default();
    let computed = evaluated.clone();
    let rx = spawn(scope, progress_of(ticket), move || {
        let mut ok = true;
        if let Some((answers, mut copy, reads)) = reading {
            ok = answers.compute(&mut copy, &reads, &counting.now);
            counting.before.store(reads.len(), Ordering::Relaxed);
            counting.now.store(0, Ordering::Relaxed);
        }
        if ok && !commands.is_empty() {
            let result = ahead.evaluate_counting(&commands, &counting.now).ok();
            if let Ok(mut model) = computed.lock() {
                *model = result;
            }
        }
        None
    })?;
    Some((rx, kept, steps, answers, evaluated))
}

/// Start computing a design change ahead, for the design as it is now: on the window's own
/// design, the readings the batch starts with are answered ahead too ([`ahead_here`]).
fn begin_ahead(
    app: &SolveApp,
    req: &ControlRequest,
    commands: Vec<(String, Value)>,
    tries: u8,
) -> Option<(Work, Receiver<Option<Value>>, Arc<Steps>)> {
    let reads = reads_ahead(&req.method, &req.params);
    begin_ahead_for(&app.session, &app.preferences.language, req, commands, reads, tries, true)
}

fn begin_ahead_for(
    session: &solidcraft_engine::Session,
    language: &str,
    req: &ControlRequest,
    commands: Vec<(String, Value)>,
    reads: Vec<(String, Value)>,
    tries: u8,
    shown: bool,
) -> Option<(Work, Receiver<Option<Value>>, Arc<Steps>)> {
    let together = skips_moves(&req.method, &req.params, shown);
    let (rx, kept, steps, answers, evaluated) =
        evaluate_ahead_for(session, language, &req.method, &req.params, req.chat_turn.is_some(), &req.ticket, commands.clone(), reads, shown)?;
    Some((Work::Ahead { commands, doc: session.doc.clone(), revision: session.revision, tries, kept, evaluated, answers, together }, rx, steps))
}

/// Start computing `component.break_link` whole on a worker thread, preserving `session.path` so
/// relative linked `.sc` files resolve against the owning design's folder (#35347).
#[allow(clippy::too_many_arguments)]
fn start_break_link_worker(
    session: &solidcraft_engine::Session,
    req: &ControlRequest,
    params: Value,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    tries: u8,
    #[cfg(test)] gate: Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<(Work, Receiver<Option<Value>>)> {
    let scope = crate::control::request_scope_for_control(session, req).ok()?;
    let mut copy = session.scratch();
    // Resolve relative linked design files against the owning design's path.
    copy.path.clone_from(&session.path);
    if let Some(level) = level {
        copy.param_check = level;
    }
    let (tx, prepared) = std::sync::mpsc::channel();
    let progress = progress_of(&req.ticket);
    let warm_progress = progress.clone();
    let reported = progress.clone();
    let work_params = params.clone();
    let done = spawn(scope, progress, move || {
        #[cfg(test)]
        if let Some(gate) = gate
            && let Ok(guard) = gate.lock()
        {
            let _ = guard.recv();
        }
        let result = copy.compute_commands(&[("component.break_link".into(), work_params)], None);
        if let Ok(computed) = &result {
            let _ = warm_plugin_display(computed, quality, &warm_progress);
        }
        let _ = tx.send(result);
        None
    })?;
    Some((
        Work::BreakLink {
            prepared,
            params,
            level,
            doc: session.doc.clone(),
            revision: session.revision,
            undo_len: session.undo.len(),
            path: session.path.clone(),
            tries,
            progress: reported,
        },
        done,
    ))
}

impl SolveApp {
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn hold_form_answer_for_test(
        &mut self,
        turn: Option<Arc<std::sync::atomic::AtomicBool>>,
    ) -> (std::sync::mpsc::Sender<Option<Value>>, Receiver<Value>) {
        let (mut req, reply) = ControlRequest::new("engine.execute", json!({"command":FORM_VALIDATION,"params":{}}));
        req.chat_turn = turn;
        req.ticket.computing(false);
        let (tx, done) = std::sync::mpsc::channel();
        self.control_answering.push(ControlJob {
            req,
            work: Work::FormValidation { replied: false },
            done,
            started: crate::now_ms(),
            label: FORM_VALIDATION.into(),
            steps: None,
        });
        (tx, reply)
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn finish_control_answers_for_test(&mut self) -> Result<(), std::sync::mpsc::RecvError> {
        for job in std::mem::take(&mut self.control_answering) {
            let reply = job.done.recv()?;
            self.answered(job, reply);
        }
        Ok(())
    }

    /// Wait for the worker of the agent's request computing off the window thread, so the next
    /// [`SolveApp::poll_control_jobs`] finds it done, as a frame after it would.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn wait_control_job_for_test(&mut self) {
        if let Some(job) = self.control_job.as_mut() {
            let (tx, done) = std::sync::mpsc::channel();
            if let Ok(result) = job.done.recv() {
                let _ = tx.send(result);
            }
            job.done = done;
        }
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn advance_form_validation_for_test(&mut self, stamp: Option<&FormStamp>, input: Option<&Arc<FormInput>>, error: Option<&str>) {
        self.poll_form_validation_prepared(stamp, input, error);
    }

    #[cfg(all(test, not(target_arch = "wasm32")))]
    pub(crate) fn fail_form_validation_spawn_for_test(&mut self) -> Result<Option<solidcraft_engine::io::vfs::PathScope>, &'static str> {
        let request = self.control_form_validation.pop_front().ok_or("no Form CAD read is awaiting a worker")?;
        let mut forwarded = None;
        self.start_form_validation_with(request, |scope, _work| {
            forwarded = scope;
            None
        });
        Ok(forwarded)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn queue_form_validation(&mut self, req: ControlRequest) {
        if req.refuse_cancelled_chat() {
            return;
        }
        // Match control::handle's metadata error ordering and echo policy.
        let echo = match crate::control::request_param_check(&req.method, &req.params) {
            Ok(level) => level,
            Err(error) => {
                let _ = req.reply.send(json!({"ok":false,"error":error}));
                return;
            }
        };
        let scope = match crate::control::request_scope_for_control(&self.session, &req) {
            Ok(scope) => scope,
            Err(error) => {
                let _ = req.reply.send(json!({"ok":false,"error":error}));
                return;
            }
        };
        let Some((_, params)) = executed(&req.params) else {
            let _ = req.reply.send(json!({"ok":false,"error":"missing Form validation command"}));
            return;
        };
        let level = echo.unwrap_or(self.session.param_check);
        if let Some(spec) = solidcraft_engine::find_command(FORM_VALIDATION) {
            let own = self.session.param_check;
            self.session.param_check = level;
            let allowed = solidcraft_engine::io::vfs::scoped(scope.clone(), || self.session.check_command(spec, &params));
            self.session.param_check = own;
            if let Err(error) = allowed {
                let _ = req.reply.send(validation_reply(Err(error), echo));
                return;
            }
        }
        req.ticket.computing(false);
        let (stamp, input) = crate::forms_prototype::validation_prepared(self);
        let source = match (input, stamp) {
            (Some(input), _) => FormValidationSource::Ready(Some(input)),
            (None, Some(stamp)) => FormValidationSource::Preparing(stamp),
            (None, None) => FormValidationSource::Ready(None),
        };
        let request = FormValidationRequest { req, params, level, echo, scope, source };
        if self.control_form_validation.is_empty()
            && self.control_answering.len() < MAX_ANSWERING
            && matches!(request.source, FormValidationSource::Ready(_))
        {
            self.start_form_validation(request);
        } else if self.control_form_validation.len() < MAX_FORM_VALIDATION_WAITING {
            self.control_form_validation.push_back(request);
        } else {
            validation_failed(&request.req, request.echo, "too many Form CAD checks are awaiting preparation or an answer slot (maximum 256)");
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_form_validation(&mut self, request: FormValidationRequest) {
        let progress = progress_of(&request.req.ticket);
        self.start_form_validation_with(request, |scope, work| spawn(scope, progress, work));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_form_validation_with(
        &mut self,
        request: FormValidationRequest,
        launch: impl FnOnce(Option<solidcraft_engine::io::vfs::PathScope>, AnswerTask) -> AnswerChannel,
    ) {
        let FormValidationRequest { req, params, level, echo, scope, source } = request;
        if refuse_cancelled_validation(&req) {
            return;
        }
        let FormValidationSource::Ready(input) = source else {
            validation_failed(&req, echo, "the Form CAD input was not prepared");
            return;
        };
        let rx = launch(scope, Box::new(move || Some(compute_validation(&params, level, echo, input))));
        match rx {
            Some(done) => self.control_answering.push(ControlJob {
                label: label(self, FORM_VALIDATION),
                req,
                work: Work::FormValidation { replied: false },
                done,
                started: crate::now_ms(),
                steps: None,
            }),
            None => validation_failed(&req, echo, "could not start the Form CAD check worker"),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_form_validation(&mut self, ctx: &egui::Context) {
        if self.control_form_validation.is_empty() {
            return;
        }
        // One source lookup per frame, independent of the number waiting.
        let (current, input) = crate::forms_prototype::validation_prepared(self);
        let error = current.as_ref().and_then(|stamp| crate::forms_prototype::validation_preparation_error(self, stamp)).map(str::to_owned);
        self.poll_form_validation_prepared(current.as_ref(), input.as_ref(), error.as_deref());
        if !self.control_form_validation.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn poll_form_validation_prepared(&mut self, current: Option<&FormStamp>, input: Option<&Arc<FormInput>>, error: Option<&str>) {
        let count = self.control_form_validation.len();
        for _ in 0..count {
            let Some(mut request) = self.control_form_validation.pop_front() else { break };
            if refuse_cancelled_validation(&request.req) {
                continue;
            }
            if let FormValidationSource::Preparing(given) = &request.source {
                if current != Some(given) {
                    validation_failed(
                        &request.req,
                        request.echo,
                        "the Form source changed while its CAD check input was preparing; request the check again",
                    );
                    continue;
                }
                if let Some(error) = error {
                    validation_failed(&request.req, request.echo, format!("the Form CAD check input could not be prepared: {error}"));
                    continue;
                }
                if let Some(input) = input {
                    request.source = FormValidationSource::Ready(Some(input.clone()));
                }
            }
            if self.control_answering.len() < MAX_ANSWERING && matches!(request.source, FormValidationSource::Ready(_)) {
                self.start_form_validation(request);
            } else {
                self.control_form_validation.push_back(request);
            }
        }
    }

    /// Run a control request here with what was computed ahead for it at hand ([`KeptResults`]):
    /// its features are found there rather than computed again on the window thread.
    pub(crate) fn run_with_kept<R>(&mut self, kept: Option<Arc<KeptResults>>, run: impl FnOnce(&mut SolveApp) -> R) -> R {
        let keeps = kept.is_some();
        if keeps {
            self.session.model.keep(kept);
        }
        let r = run(self);
        if keeps {
            self.session.model.keep(None);
        }
        r
    }

    /// [`SolveApp::run_with_kept`], with the answers of the readings computed ahead at hand too
    /// ([`ReadAnswers`]).
    pub(crate) fn run_with_ahead<R>(
        &mut self,
        kept: Arc<KeptResults>,
        evaluated: ComputedModel,
        answers: Option<Arc<ReadAnswers>>,
        run: impl FnOnce(&mut SolveApp) -> R,
    ) -> R {
        // Offer every worker result even if the bounded cache has evicted it.
        // Adoption visits the timeline but reuses its geometry instead of rebuilding it.
        if let Ok(mut model) = evaluated.lock()
            && let Some(model) = model.take()
        {
            self.session.prime(&model);
        }
        let before = std::mem::replace(&mut self.read_answers, answers);
        let r = self.run_with_kept(Some(kept), run);
        self.session.unprime();
        self.read_answers = before;
        r
    }

    /// The answer a batch's reading `id` with `params` takes from the copy that computed it
    /// ahead ([`ReadAnswers::take`]), rather than computing it here.
    pub(crate) fn read_ahead_answer(&self, id: &str, params: &Value) -> Option<Value> {
        self.read_answers.as_ref().and_then(|answers| answers.take(&self.session, id, params))
    }
}

/// A command the agent cursor acts out, evaluating ahead while the pointer glides to it.
pub struct Ahead {
    done: Receiver<Option<Value>>,
    /// What it computes, for the run once the pointer is there.
    pub(crate) kept: Arc<KeptResults>,
    pub(crate) evaluated: ComputedModel,
    /// When it started (ms).
    pub(crate) started: f64,
    /// The command, as the toolbar names it.
    pub(crate) label: String,
    /// How far it has got.
    pub(crate) steps: Arc<Steps>,
    /// What it computes, and for which design: `doc` and `revision`, as in [`Work::Ahead`].
    commands: Vec<(String, Value)>,
    doc: Arc<solidcraft_engine::doc::Document>,
    revision: u64,
    tries: u8,
    /// The answers of the readings the batch starts with, computed ahead too ([`reads_ahead`]).
    pub(crate) answers: Option<Arc<ReadAnswers>>,
    /// As in [`Work::Ahead`].
    together: bool,
}

impl Ahead {
    /// Start evaluating the design changes of the `request` (`method`: an `engine.execute` or an
    /// `engine.batch`) the pointer acts out, and answering the readings it starts with
    /// ([`ahead_here`]); `None` when it just runs once the pointer is there (not computed off the
    /// window thread, or nothing to compute).
    pub(crate) fn begin(app: &SolveApp, req: &ControlRequest) -> Option<Ahead> {
        app.apply_off_thread?;
        if !app.preferences.agent_off_thread || app.file_load_holds() || app.file_picker.is_some() {
            return None;
        }
        let (reads, commands) = ahead_here(&req.method, &req.params);
        Self::start(app, &req.method, &req.params, req.chat_turn.is_some(), &req.ticket, commands, reads, 0)
    }

    #[allow(clippy::too_many_arguments)]
    fn start(
        app: &SolveApp,
        method: &str,
        request: &Value,
        in_chat_turn: bool,
        ticket: &Ticket,
        commands: Vec<(String, Value)>,
        reads: Vec<(String, Value)>,
        tries: u8,
    ) -> Option<Ahead> {
        let label = label(app, &reads.first().or(commands.first())?.0);
        let (done, kept, steps, answers, evaluated) =
            evaluate_ahead_for(&app.session, &app.preferences.language, method, request, in_chat_turn, ticket, commands.clone(), reads, true)?;
        let (doc, revision) = (app.session.doc.clone(), app.session.revision);
        let together = skips_moves(method, request, true);
        Some(Ahead { done, kept, started: crate::now_ms(), label, steps, commands, doc, revision, tries, answers, evaluated, together })
    }

    /// A person's edit went first (as for [`Work::Ahead`]): this was computed for another design.
    pub(crate) fn stale(&self, app: &SolveApp) -> bool {
        (!Arc::ptr_eq(&app.session.doc, &self.doc) || app.session.revision != self.revision) && self.tries < MAX_TRIES
    }

    /// Computed again for the design as it is now, off the window thread.
    pub(crate) fn restart(&self, app: &SolveApp, method: &str, request: &Value, in_chat_turn: bool, ticket: &Ticket) -> Option<Ahead> {
        let reads = reads_ahead(method, request);
        let again = Self::start(app, method, request, in_chat_turn, ticket, self.commands.clone(), reads, self.tries + 1)?;
        ticket.computing(false);
        Some(Ahead { started: self.started, ..again })
    }

    /// The evaluation is in (or its worker ended).
    pub(crate) fn finished(&self) -> bool {
        !matches!(self.done.try_recv(), Err(TryRecvError::Empty))
    }
}

/// The design changes a request (`method`, `params`) would make that can be computed ahead: an
/// `engine.execute` of such a command, or those of a batch or a script ([`batch_ahead`]).
/// Empty: it just runs.
fn ahead_commands(method: &str, p: &Value) -> Vec<(String, Value)> {
    match method {
        "engine.execute" | "command" => match executed(p) {
            Some((command, params)) if computes_ahead(command, &params) => vec![(command.to_string(), params)],
            _ => Vec::new(),
        },
        "engine.batch" | "engine.script" if batch_computes_ahead(p) => batch_ahead(p).into_iter().map(|(_, c)| c).collect(),
        _ => Vec::new(),
    }
}

/// Whether the design changes of a batch's or a script's steps are computed ahead.
fn batch_computes_ahead(p: &Value) -> bool {
    !batch_timed(p) && !batch_refused(p)
}

/// Whether a batch asks for its steps' times (`timings`, `profile`): its design changes are not
/// computed ahead then, as a design change's time is the window's run of it. Its readings
/// answered on a copy are, as without them ([`reads_ahead`]): their time is the copy's, which
/// their timing row reports, and the other steps run only on the window ([`ReadAnswers::compute`]).
fn batch_timed(p: &Value) -> bool {
    ["timings", "profile"].iter().any(|k| p.get(*k).and_then(Value::as_bool) == Some(true))
}

/// Whether a batch is refused before any step runs (a step loads a file, runs a plugin or goes
/// to another design): nothing to compute, the refusal comes at once.
fn batch_refused(p: &Value) -> bool {
    request_steps(p).is_some_and(|steps| crate::control::batch_refusal(steps).is_some())
}

/// What a request computes ahead for the window's own design: the readings a batch starts with
/// that are answered on a copy ([`reads_ahead`]), and the design changes after them computed
/// ahead as [`ahead_commands`] computes them.
fn ahead_here(method: &str, p: &Value) -> (Vec<(String, Value)>, Vec<(String, Value)>) {
    let reads = reads_ahead(method, p);
    if reads.is_empty() {
        return (reads, ahead_commands(method, p));
    }
    if !batch_computes_ahead(p) {
        return (reads, Vec::new());
    }
    let after = batch_ahead(p).into_iter().filter(|(i, _)| *i >= reads.len()).map(|(_, c)| c).collect();
    (reads, after)
}

/// The steps a batch (or a script) starts with that leave the session as they find it
/// ([`steady`]), when one of them is a reading answered on a copy ([`answered_ahead`]): an agent
/// checking an assembly of about a thousand bodies sent `inspect.free_occurrences` and
/// `inspect.sweep_clearance` in batches, which held the window for three to nine minutes, while
/// the same reading sent alone ran on a copy. These steps run on a copy, in their order, before
/// the batch runs here; each of those readings then takes its answer from the copy
/// ([`ReadAnswers`]). Nothing before them changes the session, so they read there what they
/// would read here. A batch with `timings` or `profile` has them answered ahead too: such a
/// batch with one `inspect.sweep_clearance` held the window for ten minutes (#32483). Empty: none.
fn reads_ahead(method: &str, p: &Value) -> Vec<(String, Value)> {
    if !matches!(method, "engine.batch" | "engine.script") || batch_refused(p) {
        return Vec::new();
    }
    let reads: Vec<(String, Value)> = batch_runs(p).into_iter().map_while(|run| run.filter(|(c, params)| steady(c, params))).collect();
    if reads.iter().any(|(c, params)| spec_id(c).is_some_and(|id| answered_ahead(id, params))) { reads } else { Vec::new() }
}

/// Whether a batch step leaves the session as the steps after it find it: a reading (one that
/// only reads, or one of [`READ_ON_A_COPY`]) or a checkpoint taken. Not one that writes a file
/// ([`writes_on_a_copy`]): computed ahead, it could write its file twice.
fn steady(command: &str, params: &Value) -> bool {
    spec_id(command).is_some_and(|id| {
        !changes_copy_read(id, params)
            && !writes_on_a_copy(id, params)
            && (id == "edit.checkpoint"
                || READ_ON_A_COPY.contains(&id)
                || solidcraft_engine::control_pending::command_effect(id, params) == solidcraft_control::Effect::ReadsOnly)
    })
}

/// Whether a batch's reading of [`READ_ON_A_COPY`] takes its answer from the copy that computed
/// it ahead ([`reads_ahead`]). A measure and `document.inspect` are measured ahead already (the
/// bodies keep their measure, [`measures_bodies`]), and `document.inspect` reports the design's
/// history and file, which a copy has not; a drawing's scene and a plugin's inspection keep what
/// they read on the window's session, and the parts' edges and faces are read where they show
/// now. A coloured `inspect.compare` writes face appearances and `joint.sweep` with `apply: true`
/// moves the joints (an undo step), so only their read-only forms answer ahead.
fn answered_ahead(id: &str, params: &Value) -> bool {
    READ_ON_A_COPY.contains(&id)
        && !changes_copy_read(id, params)
        && !matches!(
            id,
            "inspect.measure"
                | "document.inspect"
                | "drawing.scene"
                | "drawing.view.snapshot"
                | "plugin.inspect"
                | "plugin.check"
                | "model.edges"
                | "model.faces"
                | "model.select"
                | "inspect.machinability"
                | "inspect.undercuts"
        )
}

/// The answers of a batch's readings computed ahead on a copy ([`reads_ahead`]), in the batch's
/// order, for its run here: each reading takes the next answer rather than computing it on the
/// window thread ([`SolveApp::run`]), while the design is still the one the copy read.
pub(crate) struct ReadAnswers {
    doc: Arc<solidcraft_engine::doc::Document>,
    /// The design's revision then, which a tab switch moves on ([`ControlJob::view_changed`]).
    revision: std::sync::atomic::AtomicU64,
    /// Each reading's command id, its parameters, its answer and the time it took on the copy
    /// (its kernel share too).
    answers: std::sync::Mutex<std::collections::VecDeque<(String, Value, Value, solidcraft_engine::timing::Step)>>,
    /// The copy's time of the answer taken last, for the timing row of its step ([`Self::took_ahead`]).
    taken: std::sync::Mutex<Option<solidcraft_engine::timing::Step>>,
    /// The batch asks for its steps' times ([`batch_timed`]).
    timed: bool,
}

impl ReadAnswers {
    fn new(session: &solidcraft_engine::Session, timed: bool) -> Self {
        ReadAnswers { doc: session.doc.clone(), revision: session.revision.into(), answers: Default::default(), taken: Default::default(), timed }
    }

    /// Run `reads` on `copy` in turn (`step`: the one running, from 1), keeping the answers of
    /// those answered ahead. Stops at the first reading that fails, returning `false` so the
    /// remaining steps and any ahead evaluation after them stay for the window. In a timed batch
    /// the other steps are passed over: they leave the session as they find it, so the readings
    /// after them answer the same, and the window runs them, timing the work they do (a measure
    /// run on the copy would leave the window's run of it a measure already taken, #3340).
    fn compute(&self, copy: &mut solidcraft_engine::Session, reads: &[(String, Value)], step: &AtomicUsize) -> bool {
        for (i, (command, params)) in reads.iter().enumerate() {
            step.store(i + 1, Ordering::Relaxed);
            let answered = spec_id(command).filter(|id| answered_ahead(id, params));
            if self.timed && answered.is_none() {
                continue;
            }
            // Timed, with its kernel share in a timed batch: its timing row is the copy's.
            let (r, took) = solidcraft_engine::timing::time(self.timed, || copy.execute(command, params));
            match r {
                Ok(answer) => {
                    if let Some(id) = answered
                        && let Ok(mut answers) = self.answers.lock()
                    {
                        answers.push_back((id.to_string(), params.clone(), answer, took));
                    }
                }
                Err(_) => return false,
            }
        }
        true
    }

    /// The answer computed ahead for the reading `id` (as registered) with `params`, when it is
    /// the next one and `session` still shows the design the copy read, the parts where they
    /// stand. Any other reading answered ahead, or another design, drops the answers left: the
    /// window computes it, and the readings after it.
    pub(crate) fn take(&self, session: &solidcraft_engine::Session, id: &str, params: &Value) -> Option<Value> {
        if !answered_ahead(id, params) {
            return None;
        }
        let mut answers = self.answers.lock().ok()?;
        let same = Arc::ptr_eq(&session.doc, &self.doc)
            && session.revision == self.revision.load(Ordering::Relaxed)
            && session.pending_poses.is_none()
            && session.drag_preview.is_none();
        let next = answers.front().is_some_and(|(next, given, ..)| next == id && given == params);
        if same && next {
            let (_, _, answer, took) = answers.pop_front()?;
            if let Ok(mut taken) = self.taken.lock() {
                *taken = Some(took);
            }
            Some(answer)
        } else {
            answers.clear();
            None
        }
    }

    /// The time the answer taken last ([`Self::take`]) took on the copy, once: the step that took
    /// it reports that time in its timing row rather than the take's.
    pub(crate) fn took_ahead(&self) -> Option<solidcraft_engine::timing::Step> {
        self.taken.lock().ok()?.take()
    }
}

/// A batch step's timing row (`timings`, `profile`): `took`, its run here, or for a reading that
/// took its answer from the copy that computed it ahead ([`ReadAnswers`]), the copy's time (the
/// batch's `total_ms` counts it too).
pub(crate) fn step_timing(
    took: solidcraft_engine::timing::Step,
    ahead: Option<solidcraft_engine::timing::Step>,
    profile: bool,
    index: usize,
    command: &str,
) -> Value {
    match ahead {
        Some(ahead) => solidcraft_engine::timing::Step { kernel: ahead.kernel.filter(|_| profile), ..ahead }.to_json(index, command),
        None => took.to_json(index, command),
    }
}

/// Whether a batch step leaves the design as it is: it only reads it (a measure, an
/// inspection), writes a file of it (a save, an export), or moves the view, the selection or a
/// checkpoint. The window runs it at its turn, as ever; the evaluation ahead passes over it.
fn leaves_the_design(command: &str, params: &Value) -> bool {
    let Some(id) = spec_id(command) else { return false };
    solidcraft_engine::control_pending::command_effect(id, params) != solidcraft_control::Effect::Changes
        || id == "edit.checkpoint"
        || id.starts_with("view.")
        || id.starts_with("select.")
}

/// Whether a batch step measures the bodies (`inspect.measure`, an inspection that measures) or
/// pairs of them (`inspect.clearance`, `inspect.interference`): it runs ahead on the copy too. A
/// body keeps its measure (`ModelBody::measure`, shared by the copy and the design the window
/// then finds), and a pair what it came to (the session's pair caches, which the copy shares,
/// keyed by the bodies' geometry where they stand), so the step's run on the window finds every
/// body and pair measured and measures none: a cold measure of a large body took seconds on the
/// window (#29189), and the clearance checks of an agent's batch that drove the joints of an
/// assembly of about a thousand bodies held it for minutes. The copy's own answer is not used.
fn measures_bodies(command: &str) -> bool {
    matches!(spec_id(command), Some("inspect.measure" | "document.inspect" | "inspect.clearance" | "inspect.interference"))
}

/// The steps of a batch (or a script) computed ahead, each with its place among the batch's
/// steps ([`batch_runs`]): every design change that can be, and the measures
/// ([`measures_bodies`]), passing over the other steps that leave the design as it is
/// ([`leaves_the_design`]), up to the first other step. A batch that measured or saved before
/// its modelling steps had none computed ahead, and the window computed them all in one frame,
/// answering nothing meanwhile (#25448). What is computed ahead only fills the cache and the
/// bodies' measures: the window still runs the batch, every step at its turn, as before.
fn batch_ahead(p: &Value) -> Vec<(usize, (String, Value))> {
    let runs = batch_runs(p);
    // A batch that goes back to a checkpoint has its checkpoints taken on the copy too, so the
    // copy has the one it goes back to (#32460), unless a deferred run of edits comes
    // before it.
    let restores =
        runs.iter().flatten().any(|(command, params)| spec_id(command) == Some("edit.restore_checkpoint") && computes_ahead(command, params));
    let mut ahead = Vec::new();
    for (i, run) in runs.into_iter().enumerate() {
        let Some((command, params)) = run else { break };
        if computes_ahead(&command, &params) || measures_bodies(&command) || (restores && spec_id(&command) == Some("edit.checkpoint")) {
            ahead.push((i, (command, params)));
        } else if !leaves_the_design(&command, &params) {
            break;
        }
    }
    ahead
}

/// Whether `request` is a batch that goes back to its checkpoint when a step fails (`rollback`,
/// the default): it takes that checkpoint before its first step (`control::batch_steps`).
fn rolls_back(method: &str, request: &Value) -> bool {
    method == "engine.batch" && request.get("rollback").and_then(Value::as_bool) != Some(false)
}

/// Whether `request` is a batch with `coalesce_edits`: every host runs its runs of edits, moves of
/// sketch points among them, evaluating the design once.
fn coalesces_edits(method: &str, request: &Value) -> bool {
    method == "engine.batch" && request.get("coalesce_edits").and_then(Value::as_bool) == Some(true)
}

/// Whether each step in `commands` (the design-changing tail of `batch_ahead`) defers its
/// rebuild to the next step on the copy, matching the host that runs the batch
/// (`control::batch_steps`, or `control::batch_on` where it is not `shown`): two steps defer only
/// when the first leaves the design to the second there AND their indices in the batch plan are
/// consecutive (never coalescing across a skipped read-only step such as `parameters.list` or
/// `select.clear`).
fn deferred_ahead_steps(method: &str, request: &Value, commands: &[(String, Value)], reads: usize, shown: bool) -> Vec<bool> {
    let coalesce_edits = coalesces_edits(method, request);
    let edits = coalesce_edits || (rolls_back(method, request) && crate::control::defer_edit_runs());
    let moves = coalesce_edits || leaves_moves_together(method, request, shown);
    let none = vec![false; commands.len()];
    if commands.len() <= 1 || !(edits || moves) {
        return none;
    }
    let indices: Vec<usize> = batch_ahead(request).into_iter().map(|(i, _)| i).filter(|i| *i >= reads).take(commands.len()).collect();
    if indices.len() != commands.len() {
        return none;
    }
    let step = |k: usize| commands.get(k).map(|(command, params)| (command.as_str(), params));
    let deferred = |k: usize| {
        let (this, next) = step(k).zip(step(k + 1))?;
        let adjacent = indices.get(k + 1) == Some(&(indices.get(k)? + 1));
        let here = if solidcraft_engine::batch_params::moves_together(this, next) { moves } else { edits };
        Some(adjacent && here && solidcraft_engine::batch_params::defers_to_next(this, next, coalesce_edits))
    };
    (0..commands.len()).map(|k| deferred(k).unwrap_or(false)).collect()
}

/// Whether the window runs each run of sketch moves of `request` evaluating the design once, as the
/// copy it is computed on may then too ([`deferred_ahead_steps`]): a batch of the shown design
/// that goes back to a checkpoint (`control::batch_steps`), with no step the copy passes over
/// ([`batch_ahead`]) between two moves. Else the window needs the design after each move.
fn leaves_moves_together(method: &str, request: &Value, shown: bool) -> bool {
    if !shown || !rolls_back(method, request) || !crate::control::defer_edit_runs() {
        return false;
    }
    let ahead = batch_ahead(request);
    !ahead.iter().zip(ahead.iter().skip(1)).any(|((i, (command, params)), (j, (next, next_params)))| {
        i + 1 != *j && solidcraft_engine::batch_params::moves_together((command.as_str(), params), (next.as_str(), next_params))
    })
}

/// Whether what is computed for `request` lacks the designs between the moves of a run: it leaves
/// them together ([`leaves_moves_together`]) and there is a run to leave. Not with `coalesce_edits`:
/// no host runs its moves one by one.
fn skips_moves(method: &str, request: &Value, shown: bool) -> bool {
    let ahead = if !coalesces_edits(method, request) && leaves_moves_together(method, request, shown) { batch_ahead(request) } else { Vec::new() };
    ahead.iter().zip(ahead.iter().skip(1)).any(|((_, (step, params)), (_, (next, next_params)))| {
        solidcraft_engine::batch_params::moves_together((step.as_str(), params), (next.as_str(), next_params))
    })
}

/// How many of a batch's `edit.checkpoint` steps come before `commands`, the last of the steps it
/// computes ahead ([`batch_ahead`]): those its readings answered first took ([`reads_ahead`]).
/// 0 when it computes no step ahead: the copy runs nothing then.
fn checkpoints_before(request: &Value, commands: &[(String, Value)]) -> u64 {
    if commands.is_empty() {
        return 0;
    }
    let ahead = batch_ahead(request);
    let before = ahead.len().saturating_sub(commands.len());
    ahead.iter().take(before).filter(|(_, (command, _))| spec_id(command) == Some("edit.checkpoint")).count() as u64
}

/// A batch's or a script's steps: its `commands` array, or the script's bare array.
fn request_steps(p: &Value) -> Option<&Vec<Value>> {
    solidcraft_engine::script_steps(p).ok()
}

/// Every step of a batch as it will run: its command and params, `None` for a step that names
/// no command.
fn batch_runs(p: &Value) -> Vec<Option<(String, Value)>> {
    let Some(steps) = request_steps(p) else { return Vec::new() };
    // With `coalesce_parameters`, a run of parameter edits is one edit (#5822).
    let coalesce = p.get("coalesce_parameters").and_then(Value::as_bool).unwrap_or(false);
    solidcraft_engine::batch_params::plan(steps, coalesce)
        .into_iter()
        .map(|run| match run {
            solidcraft_engine::batch_params::BatchRun::Step(i) => {
                let step = steps.get(i)?;
                let command = step.get("command").or_else(|| step.get("id")).and_then(Value::as_str)?;
                // A script's step as the script runs it (`timeline.add` with the script's format, #34235).
                let params = solidcraft_engine::script_step_params(p, step).ok().filter(|v| !v.is_null()).unwrap_or(json!({}));
                Some((command.to_string(), params))
            }
            solidcraft_engine::batch_params::BatchRun::Params { changes, .. } => {
                Some(("parameters.change".to_string(), solidcraft_engine::batch_params::combined_params(&changes)))
            }
        })
        .collect()
}

/// Wait the app's wait for a worker: `Some(result)` when it finished within it.
fn within_wait(app: &SolveApp, rx: &Receiver<Option<Value>>) -> Option<Option<Value>> {
    within_wait_duration(app.apply_off_thread, rx)
}

fn within_wait_duration(wait: Option<std::time::Duration>, rx: &Receiver<Option<Value>>) -> Option<Option<Value>> {
    let wait = wait?;
    if wait.is_zero() {
        return None;
    }
    match rx.recv_timeout(wait) {
        Ok(r) => Some(r),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Some(None),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
    }
}

impl SolveApp {
    /// Since when an agent's design change has been computing off the window thread (ms), and
    /// its command.
    pub fn agent_computing(&self) -> Option<(f64, String)> {
        self.control_job
            .as_ref()
            .or(self.chat_jobs.job.as_ref())
            .map(|j| {
                let label = match (&j.work, &j.steps) {
                    (Work::Plugin { progress, names, .. }, _) => plugin_label(names, progress.item().as_ref().map(|(step, _, _)| step.as_str())),
                    (_, Some(steps)) => steps.shown(),
                    (_, None) => j.label.clone(),
                };
                (j.started, label)
            })
            .or_else(|| self.agent.computing())
    }

    /// Whether what [`SolveApp::agent_computing`] tells is a panel's run too recent to show.
    pub(crate) fn agent_quiet(&self) -> bool {
        self.control_job.as_ref().or(self.chat_jobs.job.as_ref()).is_some_and(|j| crate::plugin_menu::quiet_panel_run(self, j.req.serial))
    }

    /// How far the plugin running as the agent's command says it is, in per cent, once it says.
    pub(crate) fn agent_plugin_percent(&self) -> Option<usize> {
        match self.control_job.as_ref().or(self.chat_jobs.job.as_ref()).map(|j| &j.work) {
            Some(Work::Plugin { progress, .. }) => progress.item().map(|(_, done, total)| done.saturating_mul(100).checked_div(total).unwrap_or(0)),
            _ => None,
        }
    }

    /// How far the agent's design change computing off the window thread is, when it counts its
    /// steps ([`Steps`]).
    pub(crate) fn agent_steps(&self) -> Option<Arc<Steps>> {
        self.control_job.as_ref().or(self.chat_jobs.job.as_ref()).map_or_else(|| self.agent.computing_steps(), |j| j.steps.clone())
    }

    /// The steps of the computing batch still to come, as (number from 1, command), at most
    /// [`MAX_NEXT_SHOWN`].
    pub(crate) fn agent_next(&self) -> Vec<(usize, String)> {
        let steps = self.agent_steps();
        steps.iter().flat_map(|s| s.upcoming()).take(MAX_NEXT_SHOWN).map(|(i, l)| (i + 1, l.to_string())).collect()
    }

    /// The design changes held behind what is running, in the order they run, as (serial, command).
    pub(crate) fn agent_held(&self) -> Vec<(u64, String)> {
        let mut held: Vec<&ControlRequest> = self.control_held.iter().chain(&self.chat_jobs.held).filter(|r| changes_the_design(&r.method)).collect();
        held.sort_by_key(|r| r.serial);
        held.into_iter()
            .map(|r| {
                let first = match r.method.as_str() {
                    "engine.execute" | "command" => executed(&r.params).map(|(c, _)| c),
                    _ => r.params.get("commands").and_then(Value::as_array).and_then(|s| s.first()).and_then(crate::control::batch_step_command),
                };
                let is_batch = matches!(r.method.as_str(), "engine.batch" | "engine.script");
                let steps: Vec<String> = if is_batch {
                    let all = r.params.get("commands").and_then(Value::as_array);
                    all.into_iter().flatten().take(4).filter_map(crate::control::batch_step_command).map(|c| label(self, c)).collect()
                } else {
                    Vec::new()
                };
                if steps.len() > 1 {
                    let count = r.params.get("commands").and_then(Value::as_array).map_or(0, Vec::len);
                    let names = if count > steps.len() { steps[..3.min(steps.len())].iter().cloned().chain(["…".into()]).collect() } else { steps };
                    let language = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
                    return (r.serial, crate::agent_label::batch_in(language, &names));
                }
                (r.serial, label(self, first.unwrap_or(&r.method)))
            })
            .collect()
    }

    /// Cancel the held request with this serial (its client is told it was cancelled; it never runs).
    pub(crate) fn cancel_held(&mut self, serial: u64) {
        let removed = self
            .control_held
            .iter()
            .position(|r| r.serial == serial)
            .and_then(|at| self.control_held.remove(at))
            .or_else(|| self.chat_jobs.held.iter().position(|r| r.serial == serial).and_then(|at| self.chat_jobs.held.remove(at)));
        if let Some(req) = removed {
            req.ticket.cancel();
            let _ = req.reply.send(cancelled_reply(&req.method));
        }
    }

    /// Stop waiting for the agent's design change that is computing: it is answered as stopped
    /// and nothing of it is applied (its worker finishes on its own, unseen). Requests waiting
    /// behind it go on.
    pub fn stop_agent_command(&mut self) {
        // Its evaluation stops at its next feature: nothing of it is wanted any more.
        if let Some(steps) = self.agent_steps() {
            steps.progress.cancel();
        }
        crate::operations::ended(self, "agent", crate::operations::Outcome::Cancelled);
        let stopped = match self.control_job.take().or_else(|| self.chat_jobs.job.take()) {
            Some(job) => {
                job.req.ticket.stop();
                let writes_file = work_writes_file(&job.work);
                Some((job.req.reply, job.label, writes_file))
            }
            None => self.agent.stop().map(|(reply, label)| (reply, label, false)),
        };
        if let Some((reply, label, writes_file)) = stopped {
            let _ = reply.send(json!({
                "ok": false,
                "stopped": true,
                "error": if writes_file {
                    format!("stopped: the person at the app stopped `{label}` while it computed; the design is unchanged, but its file may still be written")
                } else {
                    format!("stopped: the person at the app stopped `{label}` while it computed; nothing was applied")
                },
            }));
        }
    }

    /// Take a control request off the window thread when it computes long (see the module
    /// notes). Returns it when it should simply run here now.
    #[cfg(test)]
    pub(crate) fn offload_control(&mut self, ctx: &egui::Context, req: ControlRequest) -> Option<ControlRequest> {
        self.offload_control_into(ctx, req, JobTarget::App)
    }

    /// Whether `req` should run on a copy off-thread (a reading, an export with
    /// `agent_off_thread`, or a dry run's batch, see `discarded_batch`), and `target`'s concurrent
    /// answering slots are all busy, so it must wait in `held` instead of falling back onto the
    /// window thread.
    pub(crate) fn copy_read_answering_full(&self, req: &ControlRequest, target: JobTarget) -> bool {
        if self.apply_off_thread.is_none() {
            return false;
        }
        let answering_len = match target {
            JobTarget::App => self.control_answering.len(),
            JobTarget::Chat => self.chat_jobs.answering.len(),
        };
        answering_len >= MAX_ANSWERING
            && (answered_on_a_copy(&self.session, req, self.preferences.agent_off_thread) || discarded_batch(&self.session, req).is_some())
    }

    pub(crate) fn offload_control_into(&mut self, ctx: &egui::Context, req: ControlRequest, target: JobTarget) -> Option<ControlRequest> {
        let req = crate::plugins::offload_control(self, ctx, req)?;
        crate::plugins::sync_policy(self);
        let job_busy = self.control_job.is_some() || self.chat_jobs.job.is_some();
        let answering_len = match target {
            JobTarget::App => self.control_answering.len(),
            JobTarget::Chat => self.chat_jobs.answering.len(),
        };
        if cfg!(not(target_arch = "wasm32"))
            && matches!(req.method.as_str(), "engine.execute" | "command")
            && let Some((command, params)) = executed(&req.params)
            && command.eq_ignore_ascii_case("plugin.run")
        {
            if job_busy {
                match target {
                    JobTarget::App => self.control_held.push_back(req),
                    JobTarget::Chat => self.chat_jobs.held.push_back(req),
                }
                return None;
            }
            let scope = match crate::control::request_scope_for_control(&self.session, &req) {
                Ok(scope) => scope,
                Err(e) => {
                    let _ = req.reply.send(json!({"ok":false,"error":e}));
                    return None;
                }
            };
            let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
            if crate::control_params::parse::<crate::control_params::Execute>(&req.params).is_err() {
                return Some(req);
            }
            // Frame discovery must not add inert panel state after the worker's source snapshot.
            solidcraft_engine::plugin::sync_panels(&mut self.session);
            crate::plugin_events::note_camera(self);
            let mut copy = self.session.scratch();
            copy.plugin_forms_interactive = crate::plugin_menu::take_interactive_run(self, req.serial);
            copy.plugin_state.user.dialog_folders = crate::plugin_menu::take_folder_consent(self, req.serial);
            if let Some(level) = level {
                copy.param_check = level;
            }
            let quality = crate::prefs::drawn_quality(self);
            let (tx, prepared) = std::sync::mpsc::channel();
            #[cfg(test)]
            let gate = self.apply_gate.clone();
            let progress = progress_of(&req.ticket);
            let warm_progress = progress.clone();
            let reported = progress.clone();
            let names = plugin_names(self, &params);
            let Some(done) = spawn(scope, progress, move || {
                #[cfg(test)]
                if let Some(gate) = gate {
                    let _ = gate.lock().ok()?.recv();
                }
                let result = copy
                    .compute_commands(&[("plugin.run".into(), params)], None)
                    .and_then(|prepared| {
                        warm_plugin_display(&prepared, quality, &warm_progress)?;
                        Ok(prepared)
                    })
                    .map_err(plugin_run_error);
                let _ = tx.send(result);
                None
            }) else {
                let _ = req.reply.send(json!({"ok":false,"error":tr!(self, "ui.plugin_start_failed")}));
                return None;
            };
            req.ticket.computing(true);
            let job = ControlJob {
                label: plugin_label(&names, None),
                req,
                work: Work::Plugin {
                    prepared,
                    disabled: self.preferences.disabled_plugins.clone(),
                    grants: self.preferences.plugin_grants.clone(),
                    limits: self.session.plugin_limits,
                    level,
                    progress: reported,
                    names,
                },
                done,
                started: crate::now_ms(),
                steps: None,
            };
            match target {
                JobTarget::App => self.control_job = Some(job),
                JobTarget::Chat => self.chat_jobs.job = Some(job),
            }
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.apply_off_thread.is_some() && is_form_validation(&req) {
            // No session/editor copy, wait-on-worker, or synchronous saturation
            // fallback. A ready producer Arc is pinned at request receipt.
            self.queue_form_validation(req);
            return None;
        }
        if self.apply_off_thread.is_none() || self.file_load_holds() || self.file_picker.is_some() {
            return Some(req);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(req.method.as_str(), "engine.execute" | "command")
            && let Some((command, _)) = executed(&req.params)
            && spec_id(command) == Some("component.extract")
        {
            if job_busy {
                let held = match target {
                    JobTarget::App => &mut self.control_held,
                    JobTarget::Chat => &mut self.chat_jobs.held,
                };
                requeue_held(held, req);
                return None;
            }
            if let Some(job) = start_extract_component_worker(
                &self.session,
                &self.preferences,
                req,
                #[cfg(test)]
                &self.apply_gate,
            ) {
                match target {
                    JobTarget::App => self.control_job = Some(job),
                    JobTarget::Chat => self.chat_jobs.job = Some(job),
                }
            }
            return None;
        }
        // Reading the design (a measure, an inspection that measures, an automatic drawing scene):
        // on a copy, answered from there, preference or not. On a large assembly it took a minute
        // on the window thread, and the window, answering nothing meanwhile, was closed as not
        // responding (#4604, #20484). A deferred drawing's `drawing.scene` settles the live sheet
        // cache, so it stays on the window thread.
        if let Some((id, params)) = copy_read_for(&self.session, &req) {
            if answering_len < MAX_ANSWERING {
                return self.answer_on_a_copy_into(req, id, params, target);
            }
            let held = match target {
                JobTarget::App => &mut self.control_held,
                JobTarget::Chat => &mut self.chat_jobs.held,
            };
            requeue_held(held, req);
            return None;
        }
        // A dry run's batch: whole on a copy, answered from there, preference or not. Its client
        // throws away what it changes, so the window's design is never touched for it.
        if let Some(q) = discarded_batch(&self.session, &req) {
            if answering_len < MAX_ANSWERING {
                return self.answer_batch_on_a_copy_into(req, q, target);
            }
            let held = match target {
                JobTarget::App => &mut self.control_held,
                JobTarget::Chat => &mut self.chat_jobs.held,
            };
            requeue_held(held, req);
            return None;
        }
        // A model render (`ui.render`): drawn beside the window from a copy, preference or not, as
        // a reading is. Building its scene and drawing it took the window seconds on a large design.
        if cfg!(not(target_arch = "wasm32"))
            && answering_len < MAX_ANSWERING
            && let Some(render) = crate::control::ui_render_beside(self, &req)
        {
            let writes_file = render.writes_file();
            #[cfg(test)]
            let gate = self.apply_gate.clone();
            let Some(done) = draw_beside(
                render,
                &req.ticket,
                #[cfg(test)]
                gate,
            ) else {
                return Some(req);
            };
            let job = ControlJob {
                label: label(self, "ui.render"),
                req,
                work: Work::Answer { inspection: None, writes_file, file_copy_uid: None },
                done,
                started: crate::now_ms(),
                steps: None,
            };
            match within_wait(self, &job.done) {
                Some(reply) => self.answered(job, reply),
                None => {
                    job.req.ticket.computing(writes_file);
                    match target {
                        JobTarget::App => self.control_answering.push(job),
                        JobTarget::Chat => self.chat_jobs.answering.push(job),
                    }
                }
            }
            return None;
        }
        if !self.preferences.agent_off_thread {
            return Some(req);
        }
        // An export: on a copy, answered from there. When every place is taken it waits held,
        // as a reading does: on the window thread, a large design's export held it for minutes.
        if let Some((id, params)) = exporting(&req) {
            if answering_len < MAX_ANSWERING {
                return self.answer_on_a_copy_into(req, id, params, target);
            }
            let held = match target {
                JobTarget::App => &mut self.control_held,
                JobTarget::Chat => &mut self.chat_jobs.held,
            };
            requeue_held(held, req);
            return None;
        }
        // Read-only queries never evaluate ahead onto `control_job` (which could overwrite an in-flight job).
        if is_read_only_request(&req) {
            return Some(req);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(req.method.as_str(), "engine.execute" | "command")
            && let Some((command, _)) = executed(&req.params)
            && spec_id(command) == Some("edit.restore_checkpoint")
        {
            if self.saving.is_some() || crate::edit_in_place::saving_finish_host(self) {
                return Some(req);
            }
            if job_busy {
                let held = match target {
                    JobTarget::App => &mut self.control_held,
                    JobTarget::Chat => &mut self.chat_jobs.held,
                };
                requeue_held(held, req);
                return None;
            }
            if crate::sketch_view::sync(self).is_err() {
                return Some(req);
            }
            let prepared = match prepare_restore_checkpoint_request(&self.session, req) {
                Ok(prepared) => prepared,
                Err(fallback) => return fallback.map(|req| *req),
            };
            let job = spawn_restore_checkpoint_worker(
                &self.session,
                &self.preferences,
                crate::prefs::drawn_quality(self),
                prepared,
                0,
                #[cfg(test)]
                &self.apply_gate,
            );
            match target {
                JobTarget::App => self.control_job = job,
                JobTarget::Chat => self.chat_jobs.job = job,
            }
            return None;
        }
        // `component.break_link`: runs whole on a worker with `session.path` preserved so relative
        // linked `.sc` files resolve properly and `bring_history` never freezes the window (#35347).
        if cfg!(not(target_arch = "wasm32"))
            && self.saving.is_none()
            && !crate::edit_in_place::saving_finish_host(self)
            && !self.session.provisional
            && let Some(params) = break_link_request(&req)
        {
            if job_busy {
                let held = match target {
                    JobTarget::App => &mut self.control_held,
                    JobTarget::Chat => &mut self.chat_jobs.held,
                };
                requeue_held(held, req);
                return None;
            }
            let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
            if crate::control::request_scope_for_control(&self.session, &req).is_err() {
                return Some(req);
            }
            self.session.set_validation(self.preferences.validation);
            if crate::workspace::command_receiver(self, "component.break_link", &params).is_err() {
                return Some(req);
            }
            crate::print_face_ui::sync(&mut self.session, &self.preferences);
            crate::dialogs_library::sync(&mut self.session, &self.preferences);
            let quality = crate::prefs::drawn_quality(self);
            #[cfg(test)]
            let gate = self.apply_gate.clone();
            let Some((work, done)) = start_break_link_worker(
                &self.session,
                &req,
                params,
                level,
                quality,
                0,
                #[cfg(test)]
                gate,
            ) else {
                return Some(req);
            };
            let job = ControlJob { label: label(self, "component.break_link"), req, work, done, started: crate::now_ms(), steps: None };
            if within_wait(self, &job.done).is_some() {
                self.finish_break_link_job(ctx, job, target, false);
                return None;
            }
            job.req.ticket.computing(false);
            match target {
                JobTarget::App => self.control_job = Some(job),
                JobTarget::Chat => self.chat_jobs.job = Some(job),
            }
            return None;
        }
        let (reads, commands) = ahead_here(&req.method, &req.params);
        let Some(first) = reads.first().or(commands.first()).map(|(c, _)| c.clone()) else { return Some(req) };
        let Some((work, rx, steps)) = begin_ahead(self, &req, commands, 0) else { return Some(req) };
        let job = ControlJob { label: label(self, &first), req, work, done: rx, started: crate::now_ms(), steps: Some(steps) };
        if within_wait(self, &job.done).is_some() {
            // Computed within the wait: it runs now, as before, finding what was computed.
            let Work::Ahead { kept, evaluated, answers, .. } = job.work else { return Some(job.req) };
            self.run_with_ahead(kept, evaluated, answers, |app| app.run_control(ctx, job.req));
            return None;
        }
        job.req.ticket.computing(false);
        match target {
            JobTarget::App => self.control_job = Some(job),
            JobTarget::Chat => self.chat_jobs.job = Some(job),
        }
        None
    }

    /// Run command `id` on a copy of the session, off the window thread, and answer `req` from
    /// there: at once when it is done within the app's wait, otherwise once it is in. `None`: it
    /// is taken care of; `Some`: it runs here (no threads).
    fn answer_on_a_copy_into(&mut self, req: ControlRequest, id: &'static str, params: Value, target: JobTarget) -> Option<ControlRequest> {
        let writes_file = writes_on_a_copy(id, &params);
        let Ok(scope) = crate::control::request_scope_for_control(&self.session, &req) else { return Some(req) };
        // The request's own level (#9184) checks it on the copy, and the reply says so, as
        // `control::handle` does; a word that is no level is refused there.
        let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
        // A file has the part where a release still computing puts it.
        if takes_release(id, &params, scope.as_ref()) {
            crate::joint_drag::land(self);
        }
        let mut copy = copy_session_for_read(&self.session, id, &params);
        if let Some(level) = level {
            copy.param_check = level;
        }
        // The copy has no history and no file (#9624): an inspection reports the design's own.
        let s = &self.session;
        let own = (id == "document.inspect").then(|| (s.undo.len(), s.redo.len(), s.path.clone()));
        let inspection = (id == "plugin.inspect").then(|| (self.session.uid, next_plugin_inspection()));
        #[cfg(test)]
        let gate = self.apply_gate.clone().filter(|_| inspection.is_some() || id == "file.copy");
        let rx = spawn(scope, progress_of(&req.ticket), move || {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.lock().ok()?.recv();
            }
            let mut reply = match copy.execute(id, &params) {
                Ok(mut v) => {
                    if let (Some((undo, redo, path)), Some(o)) = (own, v.as_object_mut()) {
                        o.insert("undo".into(), json!(undo));
                        o.insert("redo".into(), json!(redo));
                        o.insert("path".into(), json!(path));
                    }
                    json!({"ok": true, "result": v})
                }
                Err(e) => json!({"ok": false, "error": e.to_string()}),
            };
            if let Some(level) = level {
                reply["param_check"] = json!(level.name());
            }
            Some(reply)
        });
        let Some(rx) = rx else { return Some(req) };
        let file_copy_uid = (id == "file.copy").then_some(self.session.uid);
        let job = ControlJob {
            label: label(self, id),
            req,
            work: Work::Answer { inspection, writes_file, file_copy_uid },
            done: rx,
            started: crate::now_ms(),
            steps: None,
        };
        match within_wait(self, &job.done) {
            Some(reply) => self.answered(job, reply),
            None => {
                // Stopped, an export's worker may still write its file; a reading writes none.
                job.req.ticket.computing(writes_file);
                match target {
                    JobTarget::App => self.control_answering.push(job),
                    JobTarget::Chat => self.chat_jobs.answering.push(job),
                }
            }
        }
        None
    }

    /// Run a dry run's batch ([`discarded_batch`]) whole on a copy of the session, off the window
    /// thread, and answer `req` from there with what its run here would reply, plus
    /// `discarded: true`. `Some`: it runs here (no threads).
    fn answer_batch_on_a_copy_into(&mut self, req: ControlRequest, q: crate::control_params::Batch, target: JobTarget) -> Option<ControlRequest> {
        let Ok(scope) = crate::control::request_scope_for_control(&self.session, &req) else { return Some(req) };
        let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
        crate::plugin_events::note_camera(self);
        let mut copy = self.session.scratch();
        copy.cut_as(&self.session);
        copy.analysis = self.session.analysis;
        if let Some(level) = level {
            copy.param_check = level;
        }
        let first = q.commands.first().and_then(crate::control::batch_step_command).unwrap_or("engine.batch").to_string();
        let rx = spawn(scope, progress_of(&req.ticket), move || Some(discarded_batch_reply(&mut copy, &q, level)));
        let Some(rx) = rx else { return Some(req) };
        let job = ControlJob {
            label: label(self, &first),
            req,
            work: Work::Answer { inspection: None, writes_file: false, file_copy_uid: None },
            done: rx,
            started: crate::now_ms(),
            steps: None,
        };
        match within_wait(self, &job.done) {
            Some(reply) => self.answered(job, reply),
            None => {
                job.req.ticket.computing(false);
                match target {
                    JobTarget::App => self.control_answering.push(job),
                    JobTarget::Chat => self.chat_jobs.answering.push(job),
                }
            }
        }
        None
    }

    /// An export's or a reading's reply, from its copy, with the echo an export leaves when it
    /// runs here.
    fn answered(&mut self, job: ControlJob, reply: Option<Value>) {
        answered_on(&mut self.session, &mut self.plugins.inspection_versions, &self.preferences, job, reply);
    }

    fn poll_answering(&mut self, ctx: &egui::Context, target: JobTarget) {
        let len = match target {
            JobTarget::App => self.control_answering.len(),
            JobTarget::Chat => self.chat_jobs.answering.len(),
        };
        if len == 0 {
            return;
        }
        let mut removed = false;
        let mut i = 0;
        loop {
            let list = match target {
                JobTarget::App => &mut self.control_answering,
                JobTarget::Chat => &mut self.chat_jobs.answering,
            };
            if i >= list.len() {
                break;
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(job) = list.get_mut(i)
                && let Work::FormValidation { replied } = &mut job.work
            {
                if !*replied {
                    *replied = job.req.refuse_cancelled_chat();
                    if *replied {
                        job.req.ticket.stop();
                    } else if job.req.ticket.is_cancelled() {
                        let _ = job.req.reply.send(stopped_reply(&job.label, false));
                        *replied = true;
                    }
                }
                if let Some(reply) = job.poll() {
                    let job = list.remove(i);
                    removed = true;
                    self.answered(job, reply);
                } else {
                    i += 1;
                }
                continue;
            }
            if list.get(i).is_some_and(|job| job.req.refuse_cancelled_chat()) {
                list.remove(i);
                removed = true;
                continue;
            }
            let cancelled = list.get(i).is_some_and(|j| j.req.ticket.is_cancelled());
            match list.get(i).and_then(ControlJob::poll).or_else(|| cancelled.then_some(None)) {
                Some(reply) => {
                    let job = list.remove(i);
                    removed = true;
                    self.answered(job, reply);
                }
                None => i += 1,
            }
        }
        if removed {
            ctx.request_repaint();
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    fn poll_foreground_job(&mut self, ctx: &egui::Context, target: JobTarget) {
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(target, JobTarget::App) {
            self.poll_form_validation(ctx);
        }
        let job_ref = match target {
            JobTarget::App => self.control_job.as_ref(),
            JobTarget::Chat => self.chat_jobs.job.as_ref(),
        };
        let Some(job) = job_ref else { return };
        if crate::control::chat_turn_cancelled(job.req.chat_turn.as_deref()) {
            let taken = match target {
                JobTarget::App => self.control_job.take(),
                JobTarget::Chat => self.chat_jobs.job.take(),
            };
            if let Some(job) = taken {
                job.cancel_progress();
                if work_writes_file(&job.work) {
                    let _ = job.req.reply.send(cancelled_started_chat_reply(&job.label));
                } else {
                    let _ = job.req.refuse_cancelled_chat();
                }
            }
            return;
        }
        if crate::agent_chat::refuse_stale_review(&mut self.session, &job.req) {
            match target {
                JobTarget::App => self.control_job = None,
                JobTarget::Chat => self.chat_jobs.job = None,
            }
            return;
        }
        // The design it computes for has left the window (closed, another tab, a file opened):
        // refused now, however long its computation has left, so the requests behind it, which
        // are for the design shown, don't wait for it.
        let left = work_left(&self.session, &job.work);
        if left {
            let taken = match target {
                JobTarget::App => self.control_job.take(),
                JobTarget::Chat => self.chat_jobs.job.take(),
            };
            if let Some(job) = taken {
                job.cancel_progress();
                let _ = job.req.reply.send(design_replaced_for(&job.label, work_writes_file(&job.work)));
            }
            return;
        }
        if job.poll().is_none() && !job.req.ticket.is_cancelled() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        let taken = match target {
            JobTarget::App => self.control_job.take(),
            JobTarget::Chat => self.chat_jobs.job.take(),
        };
        let Some(job) = taken else { return };
        ctx.request_repaint();
        if matches!(job.work, Work::BreakLink { .. }) {
            self.finish_break_link_job(ctx, job, target, true);
            return;
        }
        if matches!(job.work, Work::BackgroundSketchBatch { .. }) {
            self.finish_background_sketch_batch_foreground(ctx, job, target);
            return;
        }
        if let Work::Plugin { prepared, disabled, grants, limits, level, .. } = &job.work {
            if !job.req.ticket.back() {
                let _ = job.req.reply.send(stopped_reply(&job.label, true));
                return;
            }
            let revision_before = self.session.design_revision();
            let mut stale_revision = None;
            let mut plugin_refusal = None;
            let result = if self.file_load_holds()
                || self.file_picker.is_some()
                || disabled != &self.preferences.disabled_plugins
                || grants != &self.preferences.plugin_grants
                || *limits != crate::plugins::host_limits(&self.preferences)
            {
                Err(tr!(self, "ui.plugin_context_changed").to_string())
            } else {
                prepared
                    .try_recv()
                    .map_err(|_| tr!(self, "ui.plugin_no_result").to_string())
                    .and_then(|r| {
                        r.map_err(|error| {
                            plugin_refusal = error.refusal;
                            stale_revision = error.stale;
                            error.text
                        })
                    })
                    .and_then(|prepared| {
                        let before = self.session.doc.clone();
                        // Move the redo stack instead of cloning the whole history on the window thread.
                        let redo = std::mem::take(&mut self.session.redo);
                        let undoes = prepared.undoes_own_step();
                        let chat_turn = job.req.chat_turn.as_ref();
                        let replies = crate::agent_chat::with_tool_request(self, chat_turn, |app| app.session.accept_commands(prepared));
                        // A read or a failed run leaves this design's document as it was, so the
                        // Start page stays up. A dialog edit shows this design, as clicking
                        // its tab does (`documents::switch`). A queued panel action preserves
                        // the view chosen while it was waiting or computing.
                        if replies.is_ok() && !Arc::ptr_eq(&before, &self.session.doc) {
                            if !crate::plugin_menu::is_panel_run(self, job.req.serial) {
                                self.home.open = false;
                            }
                            if undoes {
                                self.session.put_back_redo(redo);
                            }
                        } else {
                            self.session.redo = redo;
                        }
                        replies.map_err(|error| {
                            plugin_refusal = plugin_error_value(&error);
                            if let Some(solidcraft_engine::plugin::HostError::StaleRevision { expected, actual }) = error.host_error() {
                                stale_revision = Some((expected.clone(), actual.clone()));
                                error.to_string()
                            } else if error.host_error().is_some() {
                                error.to_string()
                            } else {
                                tr!(self, "ui.plugin_context_changed").to_string()
                            }
                        })
                    })
                    .and_then(|replies| {
                        replies.into_iter().last().map(|(_, reply)| reply).ok_or_else(|| tr!(self, "ui.plugin_no_result").to_string())
                    })
            };
            self.big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
            let result = result.and_then(|reply| {
                if let Some(exits) = reply.get("sketch_exits").and_then(Value::as_array) {
                    for sketch in exits {
                        self.sketch_closed(sketch.as_u64(), false);
                    }
                }
                if let Some(messages) = reply.get("messages").and_then(Value::as_array) {
                    for m in messages {
                        let level = m.get("level").and_then(Value::as_str).unwrap_or("info");
                        let text = m.get("message").and_then(Value::as_str).unwrap_or_default();
                        let error = level == "error";
                        self.messages.push(text, error, crate::now_ms());
                    }
                }
                crate::render_workspace::apply_command(self, "plugin.run", &reply)?;
                // After the new geometry is in the live session, including a run that did not
                // change the document. `accept_computed` does not copy the camera.
                self.apply_plugin_view(&reply, None);
                Ok(reply)
            });
            let result = self.command_completed("plugin.run", result);
            let mut reply = match result {
                Ok(result) => json!({"ok":true,"result":result}),
                Err(error) => {
                    let mut reply = json!({"ok":false,"error":error});
                    if let Some((expected, actual)) = stale_revision {
                        reply["kind"] = json!("stale_revision");
                        reply["expected"] = json!(expected);
                        reply["actual"] = json!(actual);
                    }
                    reply
                }
            };
            if let Some(reason) = reply.get("error").and_then(Value::as_str).and_then(solidcraft_engine::plugin::structured_tool_error) {
                reply["plugin_error"] = reason;
            } else if let Some(refusal) = plugin_refusal {
                reply["plugin_error"] = refusal;
            }
            if let Some(level) = level {
                reply["param_check"] = json!(level.name());
            }
            crate::plugin_run_failures::note(&mut self.session, &job.req.params, &reply);
            if reply["ok"] == true {
                crate::plugin_menu::run_landed(self, job.req.serial, revision_before);
            }
            let _ = job.req.reply.send(reply);
            ctx.request_repaint();
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(&job.work, Work::RestoreCheckpoint { .. }) {
            self.finish_foreground_restore_checkpoint(target, job);
            ctx.request_repaint();
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if matches!(&job.work, Work::ExtractComponent { .. }) {
            self.finish_foreground_extract_component(job);
            ctx.request_repaint();
            return;
        }
        // A file opening meanwhile: the request waits for it as any design change does.
        if (self.file_load_holds() || self.file_picker.is_some()) && job.req.ticket.wait_again() {
            self.hold_for_its_design(job, target);
            return;
        }
        // Cancelled by its client while it computed (requests behind it go on).
        if !job.req.ticket.back() {
            let _ = job.req.reply.send(stopped_reply(&job.label, false));
            return;
        }
        let Work::Ahead { commands, doc, revision, tries, kept, evaluated, answers, .. } = job.work else { return };
        let s = &self.session;
        let same = Arc::ptr_eq(&s.doc, &doc);
        if !shows_design(s, &doc) {
            let _ = job.req.reply.send(design_replaced(&job.label));
            return;
        }
        if (!same || s.revision != revision) && tries < MAX_TRIES {
            // A person's edit went first: computed again for the design as it is now.
            if let Some((work, rx, steps)) = begin_ahead(self, &job.req, commands, tries + 1) {
                job.req.ticket.computing(false);
                let next = ControlJob { work, done: rx, steps: Some(steps), ..job };
                match target {
                    JobTarget::App => self.control_job = Some(next),
                    JobTarget::Chat => self.chat_jobs.job = Some(next),
                }
                return;
            }
        }
        self.big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
        // Its reply goes to the agent as ever, seen on the way for the operations panel.
        let mut req = job.req;
        let (tap, tapped) = std::sync::mpsc::channel();
        let reply_to = std::mem::replace(&mut req.reply, tap);
        self.run_with_ahead(kept, evaluated, answers, |app| app.run_control(ctx, req));
        self.agent_replies.push((tapped, reply_to));
        self.forward_agent_replies();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish_foreground_restore_checkpoint(&mut self, target: JobTarget, job: ControlJob) {
        if (self.file_load_holds() || self.file_picker.is_some() || self.saving.is_some() || crate::edit_in_place::saving_finish_host(self))
            && job.req.ticket.wait_again()
        {
            self.hold_for_its_design(job, target);
            return;
        }
        if !job.req.ticket.back() {
            let _ = job.req.reply.send(stopped_reply(&job.label, false));
            return;
        }
        let Work::RestoreCheckpoint {
            prepared,
            params,
            checkpoint_id,
            doc,
            revision,
            checkpoint_ids,
            next_checkpoint,
            tries,
            level,
            param_warnings,
            ..
        } = job.work
        else {
            return;
        };
        if self.session.provisional {
            let _ = job.req.reply.send(restore_checkpoint_reply(
                Err("the design is still rebuilding; try again once it finishes".into()),
                level,
                param_warnings,
            ));
            return;
        }
        let scope = match crate::control::request_scope_for_control(&self.session, &job.req) {
            Ok(scope) => scope,
            Err(error) => {
                let _ = job.req.reply.send(restore_checkpoint_reply(Err(error), level, param_warnings));
                return;
            }
        };
        let same = restore_checkpoint_same_state(&self.session, &doc, revision, &checkpoint_ids, next_checkpoint);
        if !same && tries < MAX_TRIES && self.session.can_restore_checkpoint_off_thread(checkpoint_id) {
            let retry = PreparedRestoreCheckpoint { req: job.req, checkpoint_id, params, scope, level, param_warnings };
            if let Some(next) = spawn_restore_checkpoint_worker(
                &self.session,
                &self.preferences,
                crate::prefs::drawn_quality(self),
                retry,
                tries + 1,
                #[cfg(test)]
                &self.apply_gate,
            ) {
                match target {
                    JobTarget::App => self.control_job = Some(next),
                    JobTarget::Chat => self.chat_jobs.job = Some(next),
                }
            }
            return;
        }
        if !same {
            let _ = job.req.reply.send(restore_checkpoint_reply(
                Err(format!("the design changed while `{}` computed; nothing was applied", job.label)),
                level,
                param_warnings,
            ));
            return;
        }
        let was_empty = self.session.cached_world_state().is_some_and(|world| world.bodies.is_empty());
        let design_before = self.session.design_revision();
        let prev_revision = self.session.revision;
        let selected_before = self.session.selection.clone();
        let before = self.session.doc.clone();
        self.docs.camera_recalled = false;
        let result: Result<Value, String> = match prepared.try_recv() {
            Ok(Ok((made_session, out))) => {
                let chat_turn = job.req.chat_turn.as_ref();
                let accepted = crate::agent_chat::with_tool_request(self, chat_turn, |app| {
                    app.session.accept_restore_checkpoint(made_session, &params, &out).map_err(|e| e.to_string())
                });
                if accepted.is_ok() && chat_turn.is_some() {
                    self.agent_chat.clear_model_changes();
                }
                accepted.map(|()| {
                    if job.req.app_only
                        && let Some(scope) = scope.as_ref()
                    {
                        crate::linked_source::remember_links_brought_in(&before.links, &self.session.doc.links, scope);
                    }
                    self.big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
                    if was_empty
                        && self.session.forms_prototype.is_none()
                        && !self.docs.camera_recalled
                        && self.session.active_sketch.is_none()
                        && self.session.undo.len() <= 2
                        && self.session.cached_world_state().is_some_and(|world| world.bodies.len() == 1)
                    {
                        self.fit_view();
                    }
                    self.follow_view_request(false);
                    out
                })
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err("the checkpoint restore failed; the current design is unchanged".into()),
        };
        let result = self.after_command("edit.restore_checkpoint", &params, prev_revision, selected_before, result);
        let mut reply = restore_checkpoint_reply(result, level, param_warnings);
        crate::control::say_revisions(&mut reply, design_before, self.session.design_revision());
        let _ = job.req.reply.send(reply);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn finish_foreground_extract_component(&mut self, job: ControlJob) {
        let writes_file = work_writes_file(&job.work);
        if !job.req.ticket.back() {
            let _ = job.req.reply.send(stopped_reply(&job.label, writes_file));
            return;
        }
        let Work::ExtractComponent { prepared, params, doc, revision, level, param_warnings, .. } = job.work else {
            return;
        };
        let file_note = extracted_file_note(&params);
        if self.file_load_holds() || self.file_picker.is_some() {
            let _ = job.req.reply.send(extract_component_reply(
                Err(format!(
                    "a file operation opened while `{}` computed; {file_note} may already have been written, and the current design is unchanged",
                    job.label
                )),
                level,
                param_warnings,
            ));
            return;
        }
        if self.session.provisional {
            let _ = job.req.reply.send(extract_component_reply(
                Err(format!(
                    "the design is still rebuilding after `{}` computed; {file_note} may already have been written, and the current design is unchanged",
                    job.label
                )),
                level,
                param_warnings,
            ));
            return;
        }
        let scope = match crate::control::request_scope_for_control(&self.session, &job.req) {
            Ok(scope) => scope,
            Err(error) => {
                let _ = job.req.reply.send(extract_component_reply(
                    Err(format!("{error}; {file_note} may already have been written, and the current design is unchanged")),
                    level,
                    param_warnings,
                ));
                return;
            }
        };
        let same = Arc::ptr_eq(&self.session.doc, &doc);
        if !same || self.session.revision != revision {
            // Never re-run `component.extract`: its worker may already have written the file.
            let _ = job.req.reply.send(extract_component_reply(
                Err(format!(
                    "the design changed while `{}` computed; {file_note} may already have been written, and the current design is unchanged",
                    job.label
                )),
                level,
                param_warnings,
            ));
            return;
        }
        let revision_before = self.session.revision;
        let design_before = self.session.design_revision();
        let result: Result<Value, String> = match prepared.try_recv() {
            Ok(Ok((made_session, out))) => {
                let before = self.session.doc.clone();
                let accepted = crate::agent_chat::with_tool_request(self, job.req.chat_turn.as_ref(), |app| {
                    app.session
                        .accept_computed(made_session)
                        .map_err(|e| format!("{e}; {file_note} may already have been written, and the current design is unchanged"))
                });
                accepted.map(|()| {
                    self.drop_stale_undo(revision_before);
                    if job.req.app_only
                        && let Some(scope) = scope.as_ref()
                    {
                        crate::linked_source::remember_links_brought_in(&before.links, &self.session.doc.links, scope);
                    }
                    self.big_operation = true;
                    self.home.open = false;
                    crate::open_meshing::resume_if_cold(self, true);
                    out
                })
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(format!("the extract operation failed; {file_note} may already have been written, and the current design is unchanged")),
        };
        let result = self.command_completed("component.extract", result);
        crate::issue_report::ticket::log_command("component.extract", &result, "");
        let locale = solidcraft_ui_text::Locale::for_language(&self.preferences.language);
        match &result {
            Ok(_) => self.session.echo(tr!(locale, "ui.command_done", command = job.label.as_str())),
            Err(error) => self.session.echo(crate::friendly_error("component.extract", error)),
        }
        let mut reply = extract_component_reply(result, level, param_warnings);
        crate::control::say_revisions(&mut reply, design_before, self.session.design_revision());
        let _ = job.req.reply.send(reply);
    }

    /// `job`, computed for the design in the window, waits for a file: it still goes to that design
    /// when the file comes to the front, also when its request named none.
    fn hold_for_its_design(&mut self, job: ControlJob, target: JobTarget) {
        let ControlJob { mut req, work, .. } = job;
        req.started.store(false, Ordering::Relaxed);
        if let Some(doc) = work_doc(&work)
            && target == JobTarget::App
            && req.design.is_none()
            && shows_design(&self.session, doc)
        {
            req.design = Some(self.session.document_id.clone());
        }
        match target {
            JobTarget::App => self.control_held.push_front(req),
            JobTarget::Chat => self.chat_jobs.held.push_front(req),
        }
    }

    /// Apply a completed foreground `Work::BreakLink` job via `accept_commands`, or retry / fall
    /// back cleanly when the design moved concurrently while the worker ran (#35347).
    fn finish_break_link_job(&mut self, ctx: &egui::Context, job: ControlJob, target: JobTarget, notify_operations: bool) {
        if (self.file_load_holds() || self.file_picker.is_some() || self.saving.is_some() || crate::edit_in_place::saving_finish_host(self))
            && job.req.ticket.wait_again()
        {
            self.hold_for_its_design(job, target);
            return;
        }
        if !job.req.ticket.back() {
            let _ = job.req.reply.send(stopped_reply(&job.label, false));
            return;
        }
        let ControlJob { req, work, started, label, .. } = job;
        let Work::BreakLink { prepared, params, level, doc, revision, undo_len, path, tries, .. } = work else { return };
        if !shows_design(&self.session, &doc) {
            let _ = req.reply.send(design_replaced(&label));
            return;
        }
        let worker = prepared.try_recv();
        let path_same = self.session.path == path;
        let undo_same = self.session.undo.len() == undo_len;
        let same = Arc::ptr_eq(&self.session.doc, &doc) && self.session.revision == revision && path_same && undo_same;
        let stale = match &worker {
            Ok(Ok(computed)) => !(path_same && undo_same && computed.is_current(&self.session)),
            Ok(Err(_)) | Err(_) => !same,
        };
        if stale {
            if tries < MAX_TRIES && !self.session.provisional {
                self.session.set_validation(self.preferences.validation);
                crate::print_face_ui::sync(&mut self.session, &self.preferences);
                crate::dialogs_library::sync(&mut self.session, &self.preferences);
                let quality = crate::prefs::drawn_quality(self);
                #[cfg(test)]
                let gate = self.apply_gate.clone();
                if let Some((work, done)) = start_break_link_worker(
                    &self.session,
                    &req,
                    params,
                    level,
                    quality,
                    tries + 1,
                    #[cfg(test)]
                    gate,
                ) {
                    req.ticket.computing(false);
                    let next = ControlJob { req, work, done, started, label, steps: None };
                    match target {
                        JobTarget::App => self.control_job = Some(next),
                        JobTarget::Chat => self.chat_jobs.job = Some(next),
                    }
                    return;
                }
            }
            self.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
            if notify_operations {
                let mut req = req;
                let (tap, tapped) = std::sync::mpsc::channel();
                let reply_to = std::mem::replace(&mut req.reply, tap);
                self.run_control(ctx, req);
                self.agent_replies.push((tapped, reply_to));
                self.forward_agent_replies();
            } else {
                self.run_control(ctx, req);
            }
            return;
        }
        #[cfg(feature = "usage-stats")]
        let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);
        let revision_before = self.session.revision;
        let selected_before = self.session.selection.clone();
        let was_empty = self.session.undo.len() <= 2 && self.session.world_state().is_ok_and(|world| world.bodies.is_empty());
        self.docs.camera_recalled = false;
        let design_before = self.session.design_revision();
        let result = match worker {
            Ok(Ok(computed)) => crate::agent_chat::with_tool_request(self, req.chat_turn.as_ref(), |app| app.session.accept_commands(computed))
                .map_err(|e| e.to_string())
                .and_then(|replies| {
                    replies.into_iter().last().map(|(_, reply)| reply).ok_or_else(|| "component.break_link returned no result".to_string())
                }),
            Ok(Err(error)) => Err(error.to_string()),
            Err(_) => Err(format!("`{label}` ended without a result")),
        };
        self.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
        let result = self.after_command("component.break_link", &params, revision_before, selected_before, result);
        if result.is_ok()
            && was_empty
            && self.session.forms_prototype.is_none()
            && !self.docs.camera_recalled
            && self.session.active_sketch.is_none()
            && self.session.undo.len() <= 2
            && crate::open_meshing::session_world(&self.session).bodies.len() == 1
        {
            self.fit_view();
        }
        if notify_operations {
            let outcome = match &result {
                Ok(_) => crate::operations::Outcome::Done,
                Err(why) => crate::operations::Outcome::Failed(why.clone()),
            };
            crate::operations::ended(self, "agent", outcome);
        }
        let mut reply = match result {
            Ok(result) => json!({"ok": true, "result": result}),
            Err(error) => json!({"ok": false, "error": error}),
        };
        if let Some(level) = level {
            reply["param_check"] = json!(level.name());
        }
        crate::control::say_revisions(&mut reply, design_before, self.session.design_revision());
        let _ = req.reply.send(reply);
        ctx.request_repaint();
    }

    /// Each frame: exports that are done reply; a design change whose evaluation is in runs.
    /// Those their client cancelled are answered as stopped.
    pub(crate) fn poll_control_jobs(&mut self, ctx: &egui::Context) {
        if !self.agent_replies.is_empty() {
            self.forward_agent_replies();
        }
        self.poll_answering(ctx, JobTarget::App);
        self.poll_answering(ctx, JobTarget::Chat);
        self.poll_foreground_job(ctx, JobTarget::App);
        self.poll_foreground_job(ctx, JobTarget::Chat);
        self.poll_background_chat_jobs(ctx);
    }

    /// Snapshot the open designs and window configuration needed to serve background-tab chat
    /// requests without borrowing foreground tab state.
    fn snapshot_background_docs(&self) -> (Vec<solidcraft_engine::schema::documents::OpenDocument>, String, Vec<String>) {
        let open_documents = crate::documents::open_sessions(self)
            .into_iter()
            .enumerate()
            .map(|(i, s)| solidcraft_engine::schema::documents::OpenDocument {
                document_id: s.document_id.clone(),
                name: crate::documents::tab_name(self, s),
                path: s.path.clone(),
                active: i == self.docs.active,
                dirty: s.is_dirty(),
            })
            .collect();
        let shown_document_id = self.session.document_id.clone();
        let open_paths = crate::documents::open_sessions(self).into_iter().filter_map(|s| s.path.clone()).collect();
        (open_documents, shown_document_id, open_paths)
    }

    fn finish_background_effects(
        &mut self,
        saved_events: Vec<crate::control::BackgroundSavedEvent>,
        saved_recent_paths: Vec<String>,
        revoked_plugins: Vec<String>,
        starred_look: bool,
    ) {
        // A request that runs on a copy of the shown design in this frame reads the libraries as
        // the background tabs left them.
        crate::library_places::give(&mut self.session, &self.library_places);
        if starred_look {
            crate::render_workspace::library::favorites_changed(self);
        }
        if !saved_events.is_empty() || !saved_recent_paths.is_empty() {
            crate::control::post_background_saved(self, saved_events, saved_recent_paths);
        }
        if !revoked_plugins.is_empty() {
            self.session.plugin_state.grants.clone_from(&self.preferences.plugin_grants);
            let mut removed = false;
            for id in &revoked_plugins {
                removed |= self.session.plugin_state.grants.remove(id).is_some();
                for slot in self.docs.background_mut() {
                    slot.session.plugin_state.grants.remove(id);
                }
            }
            if removed {
                if let Err(e) = crate::plugins::persist_grants(self) {
                    log::warn!("plugins: {e}");
                }
                crate::plugin_slots::invalidate(self);
            }
        }
    }

    /// Poll off-thread `ChatJobs` (`answering` and `job`) on all background tabs.
    fn poll_background_chat_jobs(&mut self, ctx: &egui::Context) {
        let any_active = self.docs.background_mut().any(|slot| slot.jobs.chat_jobs.job.is_some() || !slot.jobs.chat_jobs.answering.is_empty());
        if !any_active {
            return;
        }
        let quitting = self.quit_under_way();
        let (open_documents, shown_document_id, open_paths) = self.snapshot_background_docs();
        let viewport_dark = self.viewport_dark();
        let show_grid = self.ui.show_grid;
        let view_fov = self.view_fov();
        let has_gpu = self.viewport.gpu.is_some();
        let custom_titlebar = self.custom_titlebar;
        let persist_design_present = self.services.persist_design.is_some();
        let start_page = self.home.open;
        let quality = crate::prefs::drawn_quality(self);
        #[cfg(test)]
        let apply_gate = self.apply_gate.clone();
        let mut need_repaint = false;
        let mut need_poll_repaint = false;
        let mut check_idle_release = false;
        let (saved_events, saved_recent_paths, revoked_plugins, starred_look) = {
            let SolveApp { docs, preferences, library_places, policy, keymap, help, plugins, agent_chat, frame_watch, .. } = self;
            let mut shared_chat = preferences.agent_shared_session.then_some(agent_chat);
            let mut bg = crate::control::BackgroundContext {
                preferences,
                library_places,
                policy,
                keymap,
                viewport_dark,
                show_grid,
                view_fov,
                has_gpu,
                help_gpu: help.gpu.as_deref(),
                custom_titlebar,
                persist_design_present,
                open_documents,
                shown_document_id,
                start_page,
                open_paths,
                inspection_versions: &mut plugins.inspection_versions,
                saved_events: Vec::new(),
                saved_recent_paths: Vec::new(),
                revoked_plugins: Vec::new(),
                starred_look: false,
                read_answers: None,
            };
            for slot in docs.background_mut() {
                if !slot.jobs.chat_jobs.answering.is_empty() {
                    let mut i = 0;
                    while i < slot.jobs.chat_jobs.answering.len() {
                        if slot.jobs.chat_jobs.answering.get(i).is_some_and(|job| job.req.refuse_cancelled_chat()) {
                            slot.jobs.chat_jobs.answering.remove(i);
                            check_idle_release = true;
                            continue;
                        }
                        let cancelled = slot.jobs.chat_jobs.answering.get(i).is_some_and(|j| j.req.ticket.is_cancelled());
                        match slot.jobs.chat_jobs.answering.get(i).and_then(ControlJob::poll).or_else(|| cancelled.then_some(None)) {
                            Some(reply) => {
                                let job = slot.jobs.chat_jobs.answering.remove(i);
                                answered_on(&mut slot.session, bg.inspection_versions, bg.preferences, job, reply);
                                need_repaint = true;
                                check_idle_release = true;
                            }
                            None => i += 1,
                        }
                    }
                    if !slot.jobs.chat_jobs.answering.is_empty() {
                        need_poll_repaint = true;
                    }
                }
                let Some(job) = &slot.jobs.chat_jobs.job else { continue };
                if crate::control::chat_turn_cancelled(job.req.chat_turn.as_deref()) {
                    if let Some(job) = slot.jobs.chat_jobs.job.take() {
                        job.cancel_progress();
                        if work_writes_file(&job.work) {
                            let _ = job.req.reply.send(cancelled_started_chat_reply(&job.label));
                        } else {
                            let _ = job.req.refuse_cancelled_chat();
                        }
                        check_idle_release = true;
                    }
                    continue;
                }
                if crate::agent_chat::refuse_stale_review(&mut slot.session, &job.req) {
                    slot.jobs.chat_jobs.job = None;
                    check_idle_release = true;
                    continue;
                }
                let left = work_left(&slot.session, &job.work);
                let lost = quitting && lost_by_a_quit(&job.req);
                if left || lost {
                    if let Some(job) = slot.jobs.chat_jobs.job.take() {
                        job.cancel_progress();
                        let _ = job.req.reply.send(if lost { closing() } else { design_replaced_for(&job.label, work_writes_file(&job.work)) });
                        check_idle_release = true;
                    }
                    continue;
                }
                if job.poll().is_none() && !job.req.ticket.is_cancelled() {
                    need_poll_repaint = true;
                    continue;
                }
                let Some(job) = slot.jobs.chat_jobs.job.take() else { continue };
                need_repaint = true;
                check_idle_release = true;
                if matches!(job.work, Work::BreakLink { .. }) {
                    let has_chat_turn = job.req.chat_turn.is_some();
                    need_poll_repaint |= finish_background_break_link_job(
                        slot,
                        &mut bg,
                        shared_chat.as_deref_mut().filter(|_| has_chat_turn),
                        Some(frame_watch),
                        job,
                        quality,
                        #[cfg(test)]
                        &apply_gate,
                    );
                    continue;
                }
                if matches!(job.work, Work::BackgroundSketchBatch { .. }) {
                    let has_chat_turn = job.req.chat_turn.is_some();
                    need_poll_repaint |= finish_background_sketch_batch_slot(
                        slot,
                        &mut bg,
                        shared_chat.as_deref_mut().filter(|_| has_chat_turn),
                        Some(frame_watch),
                        job,
                        quality,
                        #[cfg(test)]
                        &apply_gate,
                    );
                    continue;
                }
                if let Work::Plugin { prepared, disabled, grants, limits, level, .. } = &job.work {
                    if !job.req.ticket.back() {
                        let _ = job.req.reply.send(stopped_reply(&job.label, true));
                        continue;
                    }
                    let locale = solidcraft_ui_text::Locale::for_language(&bg.preferences.language);
                    let mut stale_revision = None;
                    let mut plugin_refusal = None;
                    let result = if disabled != &bg.preferences.disabled_plugins
                        || grants != &bg.preferences.plugin_grants
                        || *limits != crate::plugins::host_limits(bg.preferences)
                    {
                        Err(locale.text("ui.plugin_context_changed").to_string())
                    } else {
                        prepared
                            .try_recv()
                            .map_err(|_| locale.text("ui.plugin_no_result").to_string())
                            .and_then(|r| {
                                r.map_err(|error| {
                                    plugin_refusal = error.refusal;
                                    stale_revision = error.stale;
                                    error.text
                                })
                            })
                            .and_then(|prepared| {
                                let before = slot.session.doc.clone();
                                let redo = std::mem::take(&mut slot.session.redo);
                                let undoes = prepared.undoes_own_step();
                                let chat_turn = job.req.chat_turn.as_ref();
                                let chat = shared_chat.as_deref_mut().filter(|_| chat_turn.is_some()).unwrap_or(&mut slot.agent_chat);
                                let replies = crate::agent_chat::with_tool_request_on(chat, &mut slot.session, chat_turn, |session| {
                                    session.accept_commands(prepared)
                                });
                                if replies.is_err() || Arc::ptr_eq(&before, &slot.session.doc) {
                                    slot.session.redo = redo;
                                } else if undoes {
                                    slot.session.put_back_redo(redo);
                                }
                                replies.map_err(|error| {
                                    plugin_refusal = plugin_error_value(&error);
                                    if let Some(solidcraft_engine::plugin::HostError::StaleRevision { expected, actual }) = error.host_error() {
                                        stale_revision = Some((expected.clone(), actual.clone()));
                                        error.to_string()
                                    } else if error.host_error().is_some() {
                                        error.to_string()
                                    } else {
                                        locale.text("ui.plugin_context_changed").to_string()
                                    }
                                })
                            })
                            .and_then(|replies| {
                                replies.into_iter().last().map(|(_, reply)| reply).ok_or_else(|| locale.text("ui.plugin_no_result").to_string())
                            })
                    };
                    slot.big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
                    if let Ok(reply) = &result {
                        apply_background_plugin_view(&mut slot.session, &mut slot.cam, reply, bg.view_fov);
                        let label = crate::agent_label::name_in(locale, "plugin.run");
                        slot.session.echo(tr!(locale, "ui.command_done", command = label.as_str()));
                    } else if let Err(error) = &result {
                        slot.session.echo(crate::friendly_error("plugin.run", error));
                    }
                    let mut reply = match result {
                        Ok(result) => json!({"ok":true,"result":result}),
                        Err(error) => {
                            let mut reply = json!({"ok":false,"error":error});
                            if let Some((expected, actual)) = stale_revision {
                                reply["kind"] = json!("stale_revision");
                                reply["expected"] = json!(expected);
                                reply["actual"] = json!(actual);
                            }
                            reply
                        }
                    };
                    if let Some(reason) = reply.get("error").and_then(Value::as_str).and_then(solidcraft_engine::plugin::structured_tool_error) {
                        reply["plugin_error"] = reason;
                    } else if let Some(refusal) = plugin_refusal {
                        reply["plugin_error"] = refusal;
                    }
                    if let Some(level) = level {
                        reply["param_check"] = json!(level.name());
                    }
                    crate::plugin_run_failures::note(&mut slot.session, &job.req.params, &reply);
                    let _ = job.req.reply.send(reply);
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if matches!(&job.work, Work::RestoreCheckpoint { .. }) {
                    let req_shared = shared_chat.as_deref_mut().filter(|_| job.req.chat_turn.is_some());
                    if finish_background_restore_checkpoint(
                        slot,
                        bg.preferences,
                        bg.view_fov,
                        quality,
                        req_shared,
                        job,
                        #[cfg(test)]
                        &apply_gate,
                    ) {
                        need_poll_repaint = true;
                    }
                    continue;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if matches!(&job.work, Work::ExtractComponent { .. }) {
                    let req_shared = shared_chat.as_deref_mut().filter(|_| job.req.chat_turn.is_some());
                    finish_background_extract_component(slot, bg.preferences, bg.view_fov, req_shared, job);
                    continue;
                }
                if !job.req.ticket.back() {
                    let _ = job.req.reply.send(stopped_reply(&job.label, false));
                    continue;
                }
                let Work::Ahead { commands, doc, revision, tries, kept, evaluated, answers, together } = job.work else { continue };
                let same = Arc::ptr_eq(&slot.session.doc, &doc);
                if !shows_design(&slot.session, &doc) {
                    let _ = job.req.reply.send(design_replaced(&job.label));
                    continue;
                }
                let reads = reads_ahead(&job.req.method, &job.req.params);
                // Computed for the shown tab, whose batch evaluates a run of sketch moves once: here
                // each move is evaluated, so the designs between them are computed first. Once: what
                // is computed for a background tab leaves none out.
                if (together || ((!same || slot.session.revision != revision) && tries < MAX_TRIES))
                    && let Some((work, rx, steps)) =
                        begin_ahead_for(&slot.session, &bg.preferences.language, &job.req, commands, reads, tries.saturating_add(1), false)
                {
                    job.req.ticket.computing(false);
                    slot.jobs.chat_jobs.job = Some(ControlJob { work, done: rx, steps: Some(steps), ..job });
                    need_poll_repaint = true;
                    continue;
                }
                slot.big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
                // Its readings take the answers computed ahead ([`ReadAnswers`]), as on the window.
                bg.read_answers = answers;
                // The change computed beside the window is applied on it: a frame stuck in that
                // names it (#29140), as `run_control` names the shown tab's.
                let _named = crate::frame_watch::background_request(frame_watch, &job.req);
                if let Ok(mut model) = evaluated.lock()
                    && let Some(model) = model.take()
                {
                    slot.session.prime(&model);
                }
                slot.session.model.keep(Some(kept));
                let reply = crate::control::handle_background_slot(
                    slot,
                    &mut bg,
                    shared_chat.as_deref_mut().filter(|_| job.req.chat_turn.is_some()),
                    &job.req,
                );
                slot.session.model.keep(None);
                slot.session.unprime();
                bg.read_answers = None;
                let _ = job.req.reply.send(reply);
            }
            (bg.saved_events, bg.saved_recent_paths, bg.revoked_plugins, bg.starred_look)
        };
        self.finish_background_effects(saved_events, saved_recent_paths, revoked_plugins, starred_look);
        if check_idle_release {
            crate::documents::release_idle_background_forms(self);
        }
        if need_repaint {
            ctx.request_repaint();
        } else if need_poll_repaint {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    /// Drain queued per-tab chat requests on all background tabs, offloading slow reads/exports
    /// and `Ahead` modeling commands onto worker threads and executing the rest directly against
    /// each background `DocSlot`.
    pub(crate) fn drain_background_chat_jobs(&mut self, ctx: &egui::Context) {
        const PER_FRAME: usize = 64;
        if !self.docs.background_mut().any(|slot| !slot.jobs.chat_jobs.held.is_empty()) {
            return;
        }
        let quitting = self.quit_under_way();
        // Snapshot which background tabs are held by `file_load` and which queued mutating
        // requests are blocked by linked-hierarchy reservations before mutably borrowing `self.docs`.
        let mut held_tabs: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();
        let mut reserved_reasons: std::collections::BTreeMap<(u64, u64), String> = std::collections::BTreeMap::new();
        for idx in 0..self.docs.count() {
            if idx == self.docs.active {
                continue;
            }
            let Some(slot) = self.docs.slot(idx) else {
                continue;
            };
            if slot.jobs.chat_jobs.held.is_empty() {
                continue;
            }
            if self.file_load.holds_tab(slot.tab, slot.session.path.as_deref()) {
                held_tabs.insert(slot.tab);
            } else {
                for req in &slot.jobs.chat_jobs.held {
                    if crate::SolveApp::is_mutating_existing_tab(req)
                        && let Some(reason) = crate::documents::linked_hierarchy_reserved(self, slot.tab, req.chat_turn.as_ref())
                    {
                        reserved_reasons.insert((slot.tab, req.serial), reason);
                    }
                }
            }
        }
        let control_copy_uids: Vec<u64> = self.control_answering.iter().filter_map(file_copy_uid).collect();
        let (open_documents, shown_document_id, open_paths) = self.snapshot_background_docs();
        let viewport_dark = self.viewport_dark();
        let show_grid = self.ui.show_grid;
        let view_fov = self.view_fov();
        let has_gpu = self.viewport.gpu.is_some();
        let custom_titlebar = self.custom_titlebar;
        let persist_design_present = self.services.persist_design.is_some();
        let start_page = self.home.open;
        let quality = crate::prefs::drawn_quality(self);
        let apply_off_thread = self.apply_off_thread;
        #[cfg(test)]
        let apply_gate = self.apply_gate.clone();
        let mut need_repaint = false;
        let mut check_idle_release = false;
        // A request waits for its design's checks: a frame looks at them again soon.
        let mut checks_running = false;
        let (saved_events, saved_recent_paths, revoked_plugins, starred_look) = {
            let SolveApp { docs, preferences, library_places, policy, keymap, help, plugins, agent_chat, frame_watch, .. } = self;
            let mut shared_chat = preferences.agent_shared_session.then_some(agent_chat);
            let mut bg = crate::control::BackgroundContext {
                preferences,
                library_places,
                policy,
                keymap,
                viewport_dark,
                show_grid,
                view_fov,
                has_gpu,
                help_gpu: help.gpu.as_deref(),
                custom_titlebar,
                persist_design_present,
                open_documents,
                shown_document_id,
                start_page,
                open_paths,
                inspection_versions: &mut plugins.inspection_versions,
                saved_events: Vec::new(),
                saved_recent_paths: Vec::new(),
                revoked_plugins: Vec::new(),
                starred_look: false,
                read_answers: None,
            };
            'slots: for slot in docs.background_mut() {
                if held_tabs.contains(&slot.tab) {
                    continue;
                }
                for _ in 0..PER_FRAME {
                    while slot.jobs.chat_jobs.held.front().is_some_and(|r| crate::control::chat_turn_cancelled(r.chat_turn.as_deref())) {
                        if let Some(req) = slot.jobs.chat_jobs.held.pop_front() {
                            req.refuse_cancelled_chat();
                            check_idle_release = true;
                        }
                    }
                    if slot.jobs.chat_jobs.job.is_some() {
                        break;
                    }
                    // A request cancelled while it waited is answered now: it does not wait for an
                    // answering place or for the checks.
                    check_idle_release |= answer_cancelled_fronts(&mut slot.jobs.chat_jobs.held);
                    if slot.jobs.chat_jobs.held.front().is_some_and(|r| {
                        waits_for_a_file_copy(
                            r,
                            slot.session.uid,
                            control_copy_uids.iter().copied().chain(slot.jobs.chat_jobs.answering.iter().filter_map(file_copy_uid)),
                        )
                    }) {
                        break;
                    }
                    if apply_off_thread.is_some()
                        && slot.jobs.chat_jobs.answering.len() >= MAX_ANSWERING
                        && slot.jobs.chat_jobs.held.front().is_some_and(|r| {
                            answered_on_a_copy(&slot.session, r, bg.preferences.agent_off_thread)
                                || background_discarded_batch(&slot.session, r).is_some()
                        })
                    {
                        break;
                    }
                    if quitting && slot.jobs.chat_jobs.held.front().is_some_and(lost_by_a_quit) {
                        if let Some(req) = slot.jobs.chat_jobs.held.pop_front() {
                            let _ = req.reply.send(closing());
                            check_idle_release = true;
                        }
                        continue;
                    }
                    if let Some(front) = slot.jobs.chat_jobs.held.front()
                        && crate::SolveApp::is_mutating_existing_tab(front)
                        && let Some(reason) = reserved_reasons.get(&(slot.tab, front.serial))
                    {
                        if let Some(req) = slot.jobs.chat_jobs.held.pop_front() {
                            let _ = req.reply.send(json!({"ok": false, "error": reason}));
                            check_idle_release = true;
                        }
                        continue;
                    }
                    // It would wait for this design's checks on the window thread: it waits held,
                    // first in line, and runs on a frame that finds them ended (#29136).
                    if let Some(front) = slot.jobs.chat_jobs.held.front()
                        && background_checks_hold(
                            &mut slot.session,
                            &mut slot.jobs.chat_jobs.checks_waiting,
                            slot.jobs.chat_jobs.answering.len(),
                            front,
                            apply_off_thread,
                            bg.preferences.agent_off_thread,
                        )
                    {
                        checks_running = true;
                        break;
                    }
                    let Some(mut req) = slot.jobs.chat_jobs.held.pop_front() else { break };
                    check_idle_release = true;
                    if req.refuse_cancelled_chat() || crate::agent_chat::refuse_stale_review(&mut slot.session, &req) {
                        continue;
                    }
                    if let Err(error) = crate::plugins::normalize_request(&slot.session, &req.method, &mut req.params) {
                        let _ = req.reply.send(json!({"ok": false, "error": error}));
                        continue;
                    }
                    if !req.ticket.take() {
                        let _ = req.reply.send(cancelled_reply(&req.method));
                        continue;
                    }
                    req.started.store(true, Ordering::Relaxed);
                    need_repaint = true;
                    // A frame stuck in it names it (#29140), until the end of this request's turn.
                    let _named = crate::frame_watch::background_request(frame_watch, &req);
                    let is_restore = is_restore_checkpoint_restore(&req);
                    let req_shared = shared_chat.as_deref_mut().filter(|_| req.chat_turn.is_some());
                    let Some(req) = offload_background_chat_control(
                        slot,
                        &mut bg,
                        req_shared,
                        req,
                        apply_off_thread,
                        quality,
                        #[cfg(test)]
                        &apply_gate,
                    ) else {
                        if is_restore {
                            // A restore can change links/`document_id`; recompute `reserved_reasons` next frame.
                            break 'slots;
                        }
                        continue;
                    };
                    let req_shared = shared_chat.as_deref_mut().filter(|_| req.chat_turn.is_some());
                    let reply = crate::control::handle_background_slot(slot, &mut bg, req_shared, &req);
                    let _ = req.reply.send(reply);
                    if is_restore {
                        // A restore can change links/`document_id`; recompute `reserved_reasons` next frame.
                        break 'slots;
                    }
                }
            }
            (bg.saved_events, bg.saved_recent_paths, bg.revoked_plugins, bg.starred_look)
        };
        self.finish_background_effects(saved_events, saved_recent_paths, revoked_plugins, starred_look);
        if check_idle_release {
            crate::documents::release_idle_background_forms(self);
        }
        if need_repaint {
            ctx.request_repaint();
        } else if checks_running {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }

    /// Execute a single non-mutating control request directly against background `tab_id` without
    /// switching the active tab or waiting behind unrelated foreground work.
    pub(crate) fn run_background_control_request(&mut self, ctx: &egui::Context, tab_id: u64, mut req: ControlRequest) {
        if req.refuse_cancelled_chat() {
            return;
        }
        // A frame stuck in it names it (#29140).
        let _named = crate::frame_watch::background_request(&self.frame_watch, &req);
        let (open_documents, shown_document_id, open_paths) = self.snapshot_background_docs();
        let viewport_dark = self.viewport_dark();
        let show_grid = self.ui.show_grid;
        let view_fov = self.view_fov();
        let has_gpu = self.viewport.gpu.is_some();
        let custom_titlebar = self.custom_titlebar;
        let persist_design_present = self.services.persist_design.is_some();
        let start_page = self.home.open;
        let quality = crate::prefs::drawn_quality(self);
        let apply_off_thread = self.apply_off_thread;
        #[cfg(test)]
        let apply_gate = self.apply_gate.clone();
        let (saved_events, saved_recent_paths, revoked_plugins, starred_look) = {
            let SolveApp { docs, preferences, library_places, policy, keymap, help, plugins, .. } = self;
            let Some(slot) = docs.slot_for_tab_mut(tab_id) else {
                let _ = req.reply.send(json!({"ok": false, "error": "no open design matches `document` (document.list names the open designs)"}));
                return;
            };
            if crate::agent_chat::refuse_stale_review(&mut slot.session, &req) {
                return;
            }
            if let Err(error) = crate::plugins::normalize_request(&slot.session, &req.method, &mut req.params) {
                let _ = req.reply.send(json!({"ok": false, "error": error}));
                return;
            }
            if !req.ticket.take() {
                let _ = req.reply.send(cancelled_reply(&req.method));
                return;
            }
            req.started.store(true, Ordering::Relaxed);
            let mut bg = crate::control::BackgroundContext {
                preferences,
                library_places,
                policy,
                keymap,
                viewport_dark,
                show_grid,
                view_fov,
                has_gpu,
                help_gpu: help.gpu.as_deref(),
                custom_titlebar,
                persist_design_present,
                open_documents,
                shown_document_id,
                start_page,
                open_paths,
                inspection_versions: &mut plugins.inspection_versions,
                saved_events: Vec::new(),
                saved_recent_paths: Vec::new(),
                revoked_plugins: Vec::new(),
                starred_look: false,
                read_answers: None,
            };
            if let Some(req) = offload_background_chat_control(
                slot,
                &mut bg,
                None,
                req,
                apply_off_thread,
                quality,
                #[cfg(test)]
                &apply_gate,
            ) {
                let reply = crate::control::handle_background_slot(slot, &mut bg, None, &req);
                let _ = req.reply.send(reply);
            }
            (bg.saved_events, bg.saved_recent_paths, bg.revoked_plugins, bg.starred_look)
        };
        self.finish_background_effects(saved_events, saved_recent_paths, revoked_plugins, starred_look);
        crate::documents::release_background_forms_for_tab(self, tab_id);
        ctx.request_repaint();
    }

    /// Pass the replies of agents' commands that computed off the window thread on to the agent,
    /// noting each command's outcome (a reply held for later goes on when it comes).
    fn forward_agent_replies(&mut self) {
        let mut i = 0;
        while i < self.agent_replies.len() {
            let Some((tapped, _)) = self.agent_replies.get(i) else { break };
            match tapped.try_recv() {
                Ok(reply) => {
                    let (_, reply_to) = self.agent_replies.remove(i);
                    let outcome = agent_reply_outcome(&reply);
                    crate::operations::ended(self, "agent", outcome);
                    let _ = reply_to.send(reply);
                }
                // Dropped unanswered: the agent's own receiver sees that too, as before.
                Err(TryRecvError::Disconnected) => {
                    self.agent_replies.remove(i);
                }
                Err(TryRecvError::Empty) => i += 1,
            }
        }
    }

    /// Move the camera the way the matching button does, for the last view command the plugin called.
    pub(crate) fn apply_plugin_view(&mut self, reply: &Value, preview_bounds: Option<solidcraft_engine::geom::Aabb3>) {
        let Some(kind) = reply.get("view").and_then(|view| view.get("kind")).and_then(Value::as_str) else { return };
        match kind {
            "fit" | "home" => {
                if let Some(bounds) = preview_bounds {
                    self.frame_view_bounds(kind == "home", Some(bounds));
                } else {
                    let id = if kind == "home" { "view.home" } else { "view.fit" };
                    let _ = self.command_completed(id, Ok(json!({})));
                }
            }
            "camera" => {
                let Some(value) = reply.pointer("/view/camera").filter(|value| !value.is_null()) else { return };
                let Ok(camera) = serde_json::from_value::<solidcraft_viewport::Camera>(value.clone()) else { return };
                self.session.camera = Some(camera);
                self.follow_view_request(true);
            }
            "navigate" => {
                if let Some(inner) = reply.pointer("/view/reply").cloned() {
                    let _ = self.command_completed("view.navigate", Ok(inner));
                }
            }
            _ => {}
        }
    }
}

/// An export's or a reading's reply, from its copy, with the echo an export leaves when it runs
/// on `session`.
fn answered_on(
    session: &mut solidcraft_engine::Session,
    inspection_versions: &mut std::collections::BTreeMap<(u64, String), usize>,
    preferences: &crate::prefs::Prefs,
    job: ControlJob,
    reply: Option<Value>,
) {
    // What the copy evaluated to answer is done with: its bodies let go of their kernel
    // forms now, not at this session's next command (#19629).
    session.release_left();
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(job.work, Work::FormValidation { replied: true }) {
        return;
    }
    if job.req.refuse_cancelled_chat() {
        return;
    }
    let export = executed(&job.req.params).is_some_and(|(command, params)| spec_id(command).is_some_and(|id| writes_on_a_copy(id, &params)));
    let writes_file = export || matches!(job.work, Work::Answer { writes_file: true, .. });
    if !job.req.ticket.back() {
        let _ = job.req.reply.send(stopped_reply(&job.label, writes_file));
        return;
    }
    let mut reply = reply.unwrap_or_else(|| json!({"ok": false, "error": format!("`{}` ended without a reply", job.label)}));
    // Inspection runs on a scratch session. Retain its inert registration so namespaced
    // entries resolve on the live session without loading or executing code on the window.
    if reply["ok"] == true
        && let Some((command, params)) = executed(&job.req.params)
        && spec_id(command) == Some("plugin.inspect")
        && let (Some(id), Some(path)) = (reply.pointer("/result/manifest/id").and_then(Value::as_str), params.get("path").and_then(Value::as_str))
    {
        let current = match job.work {
            Work::Answer { inspection: Some((uid, version)), .. } if uid == session.uid => {
                let key = (uid, id.to_owned());
                if inspection_versions.get(&key).is_some_and(|latest| *latest > version) {
                    false
                } else {
                    inspection_versions.insert(key, version);
                    true
                }
            }
            _ => false,
        };
        if current {
            session.plugin_state.packages.insert(id.to_owned(), path.to_owned());
        } else {
            let language = solidcraft_ui_text::Locale::for_language(&preferences.language);
            reply = json!({"ok": false, "error": language.text("ui.plugin_context_changed")});
        }
    }
    if reply["ok"] == true && export {
        let language = solidcraft_ui_text::Locale::for_language(&preferences.language);
        session.echo(tr!(language, "ui.command_done", command = job.label.as_str()));
    }
    let _ = job.req.reply.send(reply);
}

/// Apply the last camera/view request from a background tab's plugin run to its stored camera.
fn apply_background_plugin_view(session: &mut solidcraft_engine::Session, cam: &mut solidcraft_viewport::Camera, reply: &Value, view_fov: f64) {
    let Some(kind) = reply.get("view").and_then(|view| view.get("kind")).and_then(Value::as_str) else { return };
    match kind {
        "fit" => crate::control::fit_background_camera(session, cam, view_fov),
        "home" => match solidcraft_engine::view::home_view(session) {
            Some(home) => *cam = home,
            None => {
                cam.set_view(solidcraft_viewport::StandardView::Iso);
                crate::control::fit_background_camera(session, cam, view_fov);
            }
        },
        "camera" => {
            let Some(value) = reply.pointer("/view/camera").filter(|value| !value.is_null()) else { return };
            let Ok(mut camera) = serde_json::from_value::<solidcraft_viewport::Camera>(value.clone()) else { return };
            if camera.is_valid() {
                camera.up = cam.up;
                *cam = camera;
            }
        }
        _ => {}
    }
}

/// Run a read/export command on a copy of a background tab's session off the window thread.
fn answer_on_a_copy_for(
    slot: &mut crate::documents::DocSlot,
    bg: &mut crate::control::BackgroundContext<'_>,
    req: ControlRequest,
    id: &'static str,
    params: Value,
    apply_off_thread: Option<std::time::Duration>,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<ControlRequest> {
    let writes_file = writes_on_a_copy(id, &params);
    let Ok(scope) = crate::control::request_scope_for_control(&slot.session, &req) else { return Some(req) };
    let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
    // A file has the part where a release still computing puts it.
    if takes_release(id, &params, scope.as_ref())
        && let Err(e) = crate::joint_drag::land_behind(slot)
    {
        log::warn!("a dragged part went back: {e}");
    }
    let mut copy = copy_session_for_read(&slot.session, id, &params);
    if let Some(level) = level {
        copy.param_check = level;
    }
    let s = &slot.session;
    let own = (id == "document.inspect").then(|| (s.undo.len(), s.redo.len(), s.path.clone()));
    let inspection = (id == "plugin.inspect").then(|| (slot.session.uid, next_plugin_inspection()));
    #[cfg(test)]
    let gate = apply_gate.clone().filter(|_| inspection.is_some() || id == "file.copy");
    let rx = spawn(scope, progress_of(&req.ticket), move || {
        #[cfg(test)]
        if let Some(gate) = gate {
            let _ = gate.lock().ok()?.recv();
        }
        let mut reply = match copy.execute(id, &params) {
            Ok(mut v) => {
                if let (Some((undo, redo, path)), Some(o)) = (own, v.as_object_mut()) {
                    o.insert("undo".into(), json!(undo));
                    o.insert("redo".into(), json!(redo));
                    o.insert("path".into(), json!(path));
                }
                json!({"ok": true, "result": v})
            }
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        };
        if let Some(level) = level {
            reply["param_check"] = json!(level.name());
        }
        Some(reply)
    });
    let Some(rx) = rx else { return Some(req) };
    let file_copy_uid = (id == "file.copy").then_some(slot.session.uid);
    let job = ControlJob {
        label: label_for(&bg.preferences.language, id),
        req,
        work: Work::Answer { inspection, writes_file, file_copy_uid },
        done: rx,
        started: crate::now_ms(),
        steps: None,
    };
    match within_wait_duration(apply_off_thread, &job.done) {
        Some(reply) => answered_on(&mut slot.session, bg.inspection_versions, bg.preferences, job, reply),
        None => {
            job.req.ticket.computing(writes_file);
            slot.jobs.chat_jobs.answering.push(job);
        }
    }
    None
}

/// Whether a step of a batch needs its design's tab active: a background tab refuses the batch.
fn names_a_window_command(steps: &[Value]) -> bool {
    steps.iter().any(|step| {
        crate::control::batch_step_command(step)
            .is_none_or(|command| crate::control::background_only_refusal(spec_id(command).unwrap_or(command)).is_some())
    })
}

/// A dry run's batch (`discard: true`) eligible to run whole on a copy for a background tab.
fn background_discarded_batch(session: &solidcraft_engine::Session, req: &ControlRequest) -> Option<crate::control_params::Batch> {
    discarded_batch(session, req).filter(|q| !names_a_window_command(&q.commands))
}

/// A copy of a background tab's `session` with the preferences a command there is given: the tab's
/// own are those of its last command, not the ones changed since.
fn background_copy(session: &solidcraft_engine::Session, prefs: &crate::prefs::Prefs) -> solidcraft_engine::Session {
    let mut copy = session.scratch();
    copy.cut_as(session);
    copy.set_validation(prefs.validation);
    crate::print_face_ui::sync(&mut copy, prefs);
    crate::dialogs_library::sync(&mut copy, prefs);
    crate::library_picks::sync(&mut copy, prefs);
    copy
}

/// Run a dry run's batch ([`discarded_batch`]) sent to a background tab whole on a copy of its
/// session, off the window thread, as `answer_batch_on_a_copy_into` does for the active design.
fn answer_batch_on_a_copy_for(
    slot: &mut crate::documents::DocSlot,
    bg: &mut crate::control::BackgroundContext<'_>,
    req: ControlRequest,
    q: crate::control_params::Batch,
    apply_off_thread: Option<std::time::Duration>,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<ControlRequest> {
    let Ok(scope) = crate::control::request_scope_for_control(&slot.session, &req) else { return Some(req) };
    let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
    let mut copy = background_copy(&slot.session, bg.preferences);
    crate::library_places::give(&mut copy, bg.library_places);
    if let Some(level) = level {
        copy.param_check = level;
    }
    let first = q.commands.first().and_then(crate::control::batch_step_command).unwrap_or("engine.batch").to_string();
    #[cfg(test)]
    let gate = apply_gate.clone();
    let Some(done) = spawn(scope, progress_of(&req.ticket), move || {
        #[cfg(test)]
        if let Some(gate) = gate {
            let _ = gate.lock().ok()?.recv();
        }
        Some(discarded_batch_reply(&mut copy, &q, level))
    }) else {
        return Some(req);
    };
    let job = ControlJob {
        label: label_for(&bg.preferences.language, &first),
        req,
        work: Work::Answer { inspection: None, writes_file: false, file_copy_uid: None },
        done,
        started: crate::now_ms(),
        steps: None,
    };
    match within_wait_duration(apply_off_thread, &job.done) {
        Some(reply) => answered_on(&mut slot.session, bg.inspection_versions, bg.preferences, job, reply),
        None => {
            job.req.ticket.computing(false);
            slot.jobs.chat_jobs.answering.push(job);
        }
    }
    None
}

/// The reply to a dry run's batch `q` run on `copy`: `discarded` tells the client that the design
/// was never changed, so there is nothing to restore.
fn discarded_batch_reply(
    copy: &mut solidcraft_engine::Session,
    q: &crate::control_params::Batch,
    level: Option<solidcraft_engine::schema::ParamCheck>,
) -> Value {
    let mut result = crate::control::batch_on(copy, q, None, |session, id, params| session.execute(id, &params).map_err(|e| e.to_string()));
    if let Some(o) = result.as_object_mut() {
        o.insert("discarded".into(), json!(true));
    }
    let mut reply = json!({"ok": true, "result": result});
    if let Some(level) = level {
        reply["param_check"] = json!(level.name());
    }
    reply
}

/// Draw `render` on a worker, in the request's folders, stopping once `ticket` is cancelled: the
/// channel its reply comes on, or `None` when no worker starts (it is drawn here then).
fn draw_beside(
    mut render: crate::control::RenderBeside,
    ticket: &Ticket,
    #[cfg(test)] gate: Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<Receiver<Option<Value>>> {
    spawn(render.take_scope(), progress_of(ticket), move || {
        #[cfg(test)]
        if let Some(gate) = gate {
            let _ = gate.lock().ok()?.recv();
        }
        render.draw()
    })
}

/// Whether `req` for a background tab's design would wait on the window thread for the SMLib
/// checks that design's last refresh left running (`control::handle_background_slot` answers with
/// every feature checked, whatever `SOLIDCRAFT_AGENT_BACKGROUND_CHECKS` says). In the desktop app
/// it waits for them held in the tab's queue instead, as a request on the active design does
/// (`SolveApp::control_checks_hold`, #29136), and runs on a frame that finds them ended, with the
/// same answer. Checks that end within [`crate::dialogs::APPLY_AT_ONCE`] are waited for here, once
/// per hold. What [`offload_background_chat_control`] answers on a copy of the design does not
/// wait for the checks, as before.
pub(crate) fn background_checks_hold(
    session: &mut solidcraft_engine::Session,
    waiting: &mut bool,
    answering: usize,
    req: &ControlRequest,
    apply_off_thread: Option<std::time::Duration>,
    agent_off_thread: bool,
) -> bool {
    let checking = |session: &solidcraft_engine::Session| apply_off_thread.is_some() && session.model.checking_features();
    if !checking(session) {
        *waiting = false;
        return false;
    }
    // Answered on a copy without the checks: a request still held for them keeps waiting, and
    // the window does not wait for them again.
    if answered_on_a_copy_now(session, answering, req, agent_off_thread) {
        return false;
    }
    if *waiting || cfg!(target_arch = "wasm32") {
        session.settle_feature_checks(false);
    } else {
        let deadline = std::time::Instant::now() + crate::dialogs::APPLY_AT_ONCE;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(1));
            session.settle_feature_checks(false);
            if !checking(session) {
                break;
            }
        }
    }
    *waiting = checking(session);
    *waiting
}

/// [`offload_background_chat_control`] answers `req` beside the window on a copy of the design
/// as it is: a plugin run, a reading on a copy, or an export while an answering place is free
/// ([`answered_on_a_copy`]).
pub(crate) fn answered_on_a_copy_now(session: &solidcraft_engine::Session, answering: usize, req: &ControlRequest, agent_off_thread: bool) -> bool {
    // A plugin's own command (`acme.gear`) is a plugin run too: the queue makes it one
    // (`plugins::normalize_request`) only once it takes the request.
    let plugin_run = cfg!(not(target_arch = "wasm32")) && matches!(req.method.as_str(), "engine.execute" | "command") && {
        let mut params = req.params.clone();
        crate::plugins::normalize_request(session, &req.method, &mut params).is_ok()
            && executed(&params).is_some_and(|(command, _)| command.eq_ignore_ascii_case("plugin.run"))
    };
    plugin_run || answered_on_a_copy(session, req, agent_off_thread && answering < MAX_ANSWERING)
}

/// Offload slow reads, exports, plugins, and `Ahead` modeling commands for a background tab's
/// agent chat onto worker threads; returns `Some(req)` when it should run inline now.
fn offload_background_chat_control(
    slot: &mut crate::documents::DocSlot,
    bg: &mut crate::control::BackgroundContext<'_>,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    req: ControlRequest,
    apply_off_thread: Option<std::time::Duration>,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<ControlRequest> {
    crate::plugins::apply_policy(&mut slot.session, bg.preferences);
    // A plugin reads them on a copy of the session.
    crate::library_picks::sync(&mut slot.session, bg.preferences);
    crate::library_places::give(&mut slot.session, bg.library_places);
    if cfg!(not(target_arch = "wasm32"))
        && matches!(req.method.as_str(), "engine.execute" | "command")
        && let Some((command, params)) = executed(&req.params)
        && command.eq_ignore_ascii_case("plugin.run")
    {
        if slot.jobs.chat_jobs.job.is_some() {
            slot.jobs.chat_jobs.held.push_back(req);
            return None;
        }
        let scope = match crate::control::request_scope_for_control(&slot.session, &req) {
            Ok(scope) => scope,
            Err(e) => {
                let _ = req.reply.send(json!({"ok": false, "error": e}));
                return None;
            }
        };
        let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
        if crate::control_params::parse::<crate::control_params::Execute>(&req.params).is_err() {
            return Some(req);
        }
        solidcraft_engine::plugin::sync_panels(&mut slot.session);
        slot.session.plugin_state.view_camera = Some(solidcraft_viewport::Camera { fov: bg.view_fov, ..slot.cam });
        let mut copy = slot.session.scratch();
        if let Some(level) = level {
            copy.param_check = level;
        }
        let (tx, prepared) = std::sync::mpsc::channel();
        #[cfg(test)]
        let gate = apply_gate.clone();
        let progress = progress_of(&req.ticket);
        let warm_progress = progress.clone();
        let reported = progress.clone();
        let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
        let entry = params.get("entry").and_then(Value::as_str).unwrap_or_default();
        let folder = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let names = (folder, entry.to_string());
        let Some(done) = spawn(scope, progress, move || {
            #[cfg(test)]
            if let Some(gate) = gate {
                let _ = gate.lock().ok()?.recv();
            }
            let result = copy
                .compute_commands(&[("plugin.run".into(), params)], None)
                .and_then(|prepared| {
                    warm_plugin_display(&prepared, quality, &warm_progress)?;
                    Ok(prepared)
                })
                .map_err(plugin_run_error);
            let _ = tx.send(result);
            None
        }) else {
            let locale = solidcraft_ui_text::Locale::for_language(&bg.preferences.language);
            let _ = req.reply.send(json!({"ok": false, "error": locale.text("ui.plugin_start_failed")}));
            return None;
        };
        req.ticket.computing(true);
        slot.jobs.chat_jobs.job = Some(ControlJob {
            label: plugin_label(&names, None),
            req,
            work: Work::Plugin {
                prepared,
                disabled: bg.preferences.disabled_plugins.clone(),
                grants: bg.preferences.plugin_grants.clone(),
                limits: slot.session.plugin_limits,
                level,
                progress: reported,
                names,
            },
            done,
            started: crate::now_ms(),
            steps: None,
        });
        return None;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(req.method.as_str(), "engine.execute" | "command")
        && let Some((command, _)) = executed(&req.params)
        && spec_id(command) == Some("component.extract")
    {
        if slot.jobs.chat_jobs.job.is_some() {
            requeue_held(&mut slot.jobs.chat_jobs.held, req);
            return None;
        }
        slot.jobs.chat_jobs.job = start_extract_component_worker(
            &slot.session,
            bg.preferences,
            req,
            #[cfg(test)]
            apply_gate,
        );
        return None;
    }
    if apply_off_thread.is_none() {
        return Some(req);
    }
    if let Some((id, params)) = copy_read_for(&slot.session, &req) {
        if slot.jobs.chat_jobs.answering.len() < MAX_ANSWERING {
            return answer_on_a_copy_for(
                slot,
                bg,
                req,
                id,
                params,
                apply_off_thread,
                #[cfg(test)]
                apply_gate,
            );
        }
        requeue_held(&mut slot.jobs.chat_jobs.held, req);
        return None;
    }
    // A dry run's batch: whole on a copy, answered from there, as on the active design.
    if let Some(q) = background_discarded_batch(&slot.session, &req) {
        if slot.jobs.chat_jobs.answering.len() < MAX_ANSWERING {
            return answer_batch_on_a_copy_for(
                slot,
                bg,
                req,
                q,
                apply_off_thread,
                #[cfg(test)]
                apply_gate,
            );
        }
        requeue_held(&mut slot.jobs.chat_jobs.held, req);
        return None;
    }
    // A model render: drawn beside the window from a copy, as on the active design.
    if cfg!(not(target_arch = "wasm32"))
        && slot.jobs.chat_jobs.answering.len() < MAX_ANSWERING
        && let Some(render) = crate::control::ui_render_beside_tab(slot, bg, &req)
    {
        let writes_file = render.writes_file();
        let Some(done) = draw_beside(
            render,
            &req.ticket,
            #[cfg(test)]
            apply_gate.clone(),
        ) else {
            return Some(req);
        };
        let label = label_for(&bg.preferences.language, "ui.render");
        let job = ControlJob {
            label,
            req,
            work: Work::Answer { inspection: None, writes_file, file_copy_uid: None },
            done,
            started: crate::now_ms(),
            steps: None,
        };
        match within_wait_duration(apply_off_thread, &job.done) {
            Some(reply) => answered_on(&mut slot.session, bg.inspection_versions, bg.preferences, job, reply),
            None => {
                job.req.ticket.computing(writes_file);
                slot.jobs.chat_jobs.answering.push(job);
            }
        }
        return None;
    }
    if !bg.preferences.agent_off_thread {
        return Some(req);
    }
    if let Some((id, params)) = exporting(&req) {
        if slot.jobs.chat_jobs.answering.len() < MAX_ANSWERING {
            return answer_on_a_copy_for(
                slot,
                bg,
                req,
                id,
                params,
                apply_off_thread,
                #[cfg(test)]
                apply_gate,
            );
        }
        requeue_held(&mut slot.jobs.chat_jobs.held, req);
        return None;
    }
    if is_read_only_request(&req) {
        return Some(req);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if matches!(req.method.as_str(), "engine.execute" | "command")
        && let Some((command, _)) = executed(&req.params)
        && spec_id(command) == Some("edit.restore_checkpoint")
    {
        if slot.jobs.chat_jobs.job.is_some() {
            requeue_held(&mut slot.jobs.chat_jobs.held, req);
            return None;
        }
        let prepared = match prepare_restore_checkpoint_request(&slot.session, req) {
            Ok(prepared) => prepared,
            Err(fallback) => return fallback.map(|req| *req),
        };
        slot.jobs.chat_jobs.job = spawn_restore_checkpoint_worker(
            &slot.session,
            bg.preferences,
            quality,
            prepared,
            0,
            #[cfg(test)]
            apply_gate,
        );
        return None;
    }
    if cfg!(not(target_arch = "wasm32"))
        && !slot.session.provisional
        && let Some(params) = break_link_request(&req)
    {
        if slot.jobs.chat_jobs.job.is_some() {
            requeue_held(&mut slot.jobs.chat_jobs.held, req);
            return None;
        }
        let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else { return Some(req) };
        if crate::control::request_scope_for_control(&slot.session, &req).is_err() {
            return Some(req);
        }
        slot.session.set_validation(bg.preferences.validation);
        crate::print_face_ui::sync(&mut slot.session, bg.preferences);
        crate::dialogs_library::sync(&mut slot.session, bg.preferences);
        let Some((work, done)) = start_break_link_worker(
            &slot.session,
            &req,
            params,
            level,
            quality,
            0,
            #[cfg(test)]
            apply_gate.clone(),
        ) else {
            return Some(req);
        };
        let job =
            ControlJob { label: label_for(&bg.preferences.language, "component.break_link"), req, work, done, started: crate::now_ms(), steps: None };
        // Never block the active viewport for `APPLY_AT_ONCE` on a background tab; `poll_background_chat_jobs`
        // picks up the result once the worker finishes.
        job.req.ticket.computing(false);
        slot.jobs.chat_jobs.job = Some(job);
        return None;
    }
    if req.method == "engine.batch"
        && slot.jobs.chat_jobs.job.is_none()
        && crate::control::request_scope_for_control(&slot.session, &req).is_ok()
        && let Err(e) = crate::joint_drag::land_behind(slot)
    {
        log::warn!("a dragged part went back: {e}");
    }
    if let Some((batch, level)) = background_sketch_batch_request(&slot.session, bg.persist_design_present, &req) {
        if slot.jobs.chat_jobs.job.is_some() {
            requeue_held(&mut slot.jobs.chat_jobs.held, req);
            return None;
        }
        if crate::control::request_scope_for_control(&slot.session, &req).is_err() {
            return Some(req);
        }
        sync_background_batch_session(&mut slot.session, bg.preferences, bg.library_places, slot.cam.up);
        let first_cmd = batch.commands.first().and_then(crate::control::command).unwrap_or("sketch.edit").to_string();
        let Some((work, done, steps)) = start_background_sketch_batch_worker(
            &slot.session,
            &bg.preferences.language,
            &req,
            batch,
            level,
            quality,
            0,
            #[cfg(test)]
            apply_gate.clone(),
        ) else {
            return Some(req);
        };
        let job =
            ControlJob { label: label_for(&bg.preferences.language, &first_cmd), req, work, done, started: crate::now_ms(), steps: Some(steps) };
        job.req.ticket.computing(false);
        slot.jobs.chat_jobs.job = Some(job);
        return None;
    }
    // As on the window's own design (`ahead_here`): the readings a batch starts with are answered
    // on a copy too, and the design changes after them computed ahead.
    let (reads, commands) = ahead_here(&req.method, &req.params);
    let Some(first) = reads.first().or(commands.first()).map(|(c, _)| c.clone()) else { return Some(req) };
    let Some((work, rx, steps)) = begin_ahead_for(&slot.session, &bg.preferences.language, &req, commands, reads, 0, false) else { return Some(req) };
    let job = ControlJob { label: label_for(&bg.preferences.language, &first), req, work, done: rx, started: crate::now_ms(), steps: Some(steps) };
    if within_wait_duration(apply_off_thread, &job.done).is_some() {
        let Work::Ahead { kept, evaluated, answers, .. } = job.work else { return Some(job.req) };
        bg.read_answers = answers;
        if let Ok(mut model) = evaluated.lock()
            && let Some(model) = model.take()
        {
            slot.session.prime(&model);
        }
        slot.session.model.keep(Some(kept));
        let reply = crate::control::handle_background_slot(slot, bg, shared_chat, &job.req);
        slot.session.model.keep(None);
        slot.session.unprime();
        bg.read_answers = None;
        let _ = job.req.reply.send(reply);
        return None;
    }
    job.req.ticket.computing(false);
    slot.jobs.chat_jobs.job = Some(job);
    None
}

#[cfg(not(target_arch = "wasm32"))]
struct PreparedRestoreCheckpoint {
    req: ControlRequest,
    checkpoint_id: u64,
    params: Value,
    scope: Option<solidcraft_engine::io::vfs::PathScope>,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    param_warnings: Vec<String>,
}

#[cfg(not(target_arch = "wasm32"))]
fn restore_checkpoint_off_thread_id(params: &Value) -> Option<u64> {
    match params.get("forget") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => {}
        Some(_) => return None,
    }
    match params.get("keep") {
        None | Some(Value::Null) | Some(Value::Bool(_)) => {}
        Some(_) => return None,
    }
    params.get("checkpoint").and_then(Value::as_u64)
}

#[cfg(not(target_arch = "wasm32"))]
fn restore_checkpoint_reply(
    result: Result<Value, String>,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    param_warnings: Vec<String>,
) -> Value {
    let mut reply = match result {
        Ok(value) => json!({"ok": true, "result": value}),
        Err(error) => json!({"ok": false, "error": error}),
    };
    crate::control::add_param_warnings(&mut reply, param_warnings);
    if let Some(level) = level {
        reply["param_check"] = json!(level.name());
    }
    reply
}

#[cfg(not(target_arch = "wasm32"))]
fn restore_checkpoint_same_state(
    session: &solidcraft_engine::Session,
    doc: &Arc<solidcraft_engine::doc::Document>,
    revision: u64,
    checkpoint_ids: &[u64],
    next_checkpoint: u64,
) -> bool {
    Arc::ptr_eq(&session.doc, doc)
        && session.revision == revision
        && session.forms_prototype.is_none()
        && session.next_checkpoint_id() == next_checkpoint
        && session.checkpoint_ids() == checkpoint_ids
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare_restore_checkpoint_request(
    session: &solidcraft_engine::Session,
    req: ControlRequest,
) -> Result<PreparedRestoreCheckpoint, Option<Box<ControlRequest>>> {
    let Ok(q) = crate::control_params::parse::<crate::control_params::Execute>(&req.params) else {
        return Err(Some(Box::new(req)));
    };
    let params = q.params();
    let Some(checkpoint_id) = restore_checkpoint_off_thread_id(&params) else {
        return Err(Some(Box::new(req)));
    };
    if session.provisional || !session.can_restore_checkpoint_off_thread(checkpoint_id) {
        return Err(Some(Box::new(req)));
    }
    let Ok(level) = crate::control::request_param_check(&req.method, &req.params) else {
        return Err(Some(Box::new(req)));
    };
    let param_warnings = match level.map(|level| crate::control::contract_check_before_run("edit.restore_checkpoint", &params, level)).transpose() {
        Ok(warnings) => warnings.unwrap_or_default(),
        Err(error) => {
            let mut reply = json!({"ok": false, "error": error});
            if let Some(level) = level {
                reply["param_check"] = json!(level.name());
            }
            let _ = req.reply.send(reply);
            return Err(None);
        }
    };
    let scope = match crate::control::request_scope_for_control(session, &req) {
        Ok(scope) => scope,
        Err(error) => {
            let _ = req.reply.send(json!({"ok": false, "error": error}));
            return Err(None);
        }
    };
    Ok(PreparedRestoreCheckpoint { req, checkpoint_id, params, scope, level, param_warnings })
}

#[cfg(not(target_arch = "wasm32"))]
fn spawn_restore_checkpoint_worker(
    session: &solidcraft_engine::Session,
    preferences: &crate::prefs::Prefs,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    prepared_req: PreparedRestoreCheckpoint,
    tries: u8,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<ControlJob> {
    let PreparedRestoreCheckpoint { req, checkpoint_id, params, scope, level, param_warnings } = prepared_req;
    let mut scratch = session.scratch_for_restore_checkpoint();
    scratch.set_validation(preferences.validation);
    scratch.plugin_state.user.import_prompt = None;
    scratch.plugin_state.user.dialog_folders = None;
    scratch.plugin_state.defer_user_settings();
    scratch.disabled_plugins = session.disabled_plugins.clone();
    scratch.plugin_limits = session.plugin_limits;
    scratch.libraries = Arc::clone(&session.libraries);
    crate::print_face_ui::sync(&mut scratch, preferences);
    crate::dialogs_library::sync(&mut scratch, preferences);
    if level.is_some() {
        scratch.param_check = solidcraft_engine::schema::ParamCheck::Off;
    }
    let (tx, prepared) = std::sync::mpsc::channel();
    #[cfg(test)]
    let gate = apply_gate.clone();
    let progress = progress_of(&req.ticket);
    let worker_progress = progress.clone();
    let worker_params = params.clone();
    let worker_scope = scope.clone();
    let language = preferences.language.clone();
    let Some(done) = spawn(worker_scope, worker_progress.clone(), move || {
        let _language = solidcraft_ui_text::scope(&language);
        #[cfg(test)]
        if let Some(gate) = gate {
            let _ = gate.lock().ok().and_then(|g| g.recv().ok());
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if worker_progress.is_cancelled() {
                return Err("checkpoint restore cancelled".into());
            }
            scratch
                .run_copy_command("edit.restore_checkpoint", &worker_params, |session| {
                    let out = session.execute("edit.restore_checkpoint", &worker_params).map_err(|e| e.to_string())?;
                    if worker_progress.is_cancelled() {
                        return Err("checkpoint restore cancelled".into());
                    }
                    if let Ok(world) = session.world_state() {
                        world.warm_display_at(quality, || !worker_progress.is_cancelled());
                    }
                    Ok(out)
                })
                .map(|out| (scratch.finish_background_work(), out))
        }))
        .unwrap_or_else(|_| Err("the checkpoint restore failed; the current design is unchanged".into()));
        let _ = tx.send(result);
        None
    }) else {
        let _ = req.reply.send(restore_checkpoint_reply(Err("could not start checkpoint restore".into()), level, param_warnings));
        return None;
    };
    req.ticket.computing(false);
    Some(ControlJob {
        label: label_for(&preferences.language, "edit.restore_checkpoint"),
        req,
        work: Work::RestoreCheckpoint {
            prepared,
            params,
            checkpoint_id,
            doc: session.doc.clone(),
            revision: session.revision,
            checkpoint_ids: session.checkpoint_ids(),
            next_checkpoint: session.next_checkpoint_id(),
            tries,
            level,
            param_warnings,
            progress,
        },
        done,
        started: crate::now_ms(),
        steps: None,
    })
}

/// Adopt (or retry/refuse) a finished `Work::RestoreCheckpoint` on its background tab. Returns
/// `true` when a retry job was spawned and needs polling.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn finish_background_restore_checkpoint(
    slot: &mut crate::documents::DocSlot,
    preferences: &crate::prefs::Prefs,
    view_fov: f64,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    job: ControlJob,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> bool {
    if !job.req.ticket.back() {
        let _ = job.req.reply.send(stopped_reply(&job.label, false));
        return false;
    }
    let Work::RestoreCheckpoint {
        prepared, params, checkpoint_id, doc, revision, checkpoint_ids, next_checkpoint, tries, level, param_warnings, ..
    } = job.work
    else {
        return false;
    };
    let crate::documents::DocSlot { session, agent_chat, cam, big_operation, jobs, .. } = slot;
    if !shows_design(session, &doc) {
        let _ = job.req.reply.send(design_replaced(&job.label));
        return false;
    }
    if session.provisional {
        let _ = job.req.reply.send(restore_checkpoint_reply(
            Err("the design is still rebuilding; try again once it finishes".into()),
            level,
            param_warnings,
        ));
        return false;
    }
    let scope = match crate::control::request_scope_for_control(session, &job.req) {
        Ok(scope) => scope,
        Err(error) => {
            let _ = job.req.reply.send(restore_checkpoint_reply(Err(error), level, param_warnings));
            return false;
        }
    };
    let same = restore_checkpoint_same_state(session, &doc, revision, &checkpoint_ids, next_checkpoint);
    if !same && tries < MAX_TRIES && session.can_restore_checkpoint_off_thread(checkpoint_id) {
        let retry = PreparedRestoreCheckpoint { req: job.req, checkpoint_id, params, scope, level, param_warnings };
        if let Some(next) = spawn_restore_checkpoint_worker(
            session,
            preferences,
            quality,
            retry,
            tries + 1,
            #[cfg(test)]
            apply_gate,
        ) {
            jobs.chat_jobs.job = Some(next);
            return true;
        }
        return false;
    }
    if !same {
        let _ = job.req.reply.send(restore_checkpoint_reply(
            Err(format!("the design changed while `{}` computed; nothing was applied", job.label)),
            level,
            param_warnings,
        ));
        return false;
    }
    let locale = solidcraft_ui_text::Locale::for_language(&preferences.language);
    let label = label_for(&preferences.language, "edit.restore_checkpoint");
    let was_empty = session.cached_world_state().is_some_and(|world| world.bodies.is_empty());
    let design_before = session.design_revision();
    let before = session.doc.clone();
    let result: Result<Value, String> = match prepared.try_recv() {
        Ok(Ok((made_session, out))) => {
            let chat_turn = job.req.chat_turn.as_ref();
            let chat = shared_chat.unwrap_or(agent_chat);
            let accepted = crate::agent_chat::with_tool_request_on(chat, session, chat_turn, |session| {
                session.accept_restore_checkpoint(made_session, &params, &out).map_err(|e| e.to_string())
            });
            if chat_turn.is_some() {
                chat.clear_model_changes();
            }
            accepted.map(|()| {
                if job.req.app_only
                    && let Some(scope) = scope.as_ref()
                {
                    crate::linked_source::remember_links_brought_in(&before.links, &session.doc.links, scope);
                }
                if was_empty
                    && session.active_sketch.is_none()
                    && session.undo.len() <= 2
                    && session.cached_world_state().is_some_and(|world| world.bodies.len() == 1)
                {
                    crate::control::fit_background_camera(session, cam, view_fov);
                }
                *big_operation |= crate::now_ms() - job.started >= crate::recovery_ui::BIG_OPERATION_MS;
                out
            })
        }
        Ok(Err(error)) => Err(error),
        Err(_) => Err("the checkpoint restore failed; the current design is unchanged".into()),
    };
    crate::issue_report::ticket::log_command("edit.restore_checkpoint", &result, " on a background tab");
    match &result {
        Ok(_) => session.echo(tr!(locale, "ui.command_done", command = label.as_str())),
        Err(error) => session.echo(crate::friendly_error("edit.restore_checkpoint", error)),
    }
    let mut reply = restore_checkpoint_reply(result, level, param_warnings);
    crate::control::say_revisions(&mut reply, design_before, session.design_revision());
    let _ = job.req.reply.send(reply);
    false
}

#[cfg(not(target_arch = "wasm32"))]
fn extract_component_reply(
    result: Result<Value, String>,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    param_warnings: Vec<String>,
) -> Value {
    let mut reply = match result {
        Ok(value) => json!({"ok": true, "result": value}),
        Err(error) => json!({"ok": false, "error": error}),
    };
    crate::control::add_param_warnings(&mut reply, param_warnings);
    if let Some(level) = level {
        reply["param_check"] = json!(level.name());
    }
    reply
}

#[cfg(not(target_arch = "wasm32"))]
fn extracted_file_note(params: &Value) -> String {
    params
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| !path.trim().is_empty())
        .map_or_else(|| "the extracted file".to_string(), |path| format!("the extracted file `{path}`"))
}

/// Validate and spawn `component.extract` on a worker thread. Always returns `None` when refused
/// or failed to spawn (after replying on `req.reply`).
#[cfg(not(target_arch = "wasm32"))]
fn start_extract_component_worker(
    session: &solidcraft_engine::Session,
    preferences: &crate::prefs::Prefs,
    req: ControlRequest,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<ControlJob> {
    if session.provisional {
        let _ = req.reply.send(json!({"ok": false, "error": "the design is still rebuilding; try again once it finishes"}));
        return None;
    }
    let q = match crate::control_params::parse::<crate::control_params::Execute>(&req.params) {
        Ok(q) => q,
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e}));
            return None;
        }
    };
    let params = q.params();
    let level = match crate::control::request_param_check(&req.method, &req.params) {
        Ok(level) => level,
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e}));
            return None;
        }
    };
    let param_warnings = match level.map(|level| crate::control::contract_check_before_run("component.extract", &params, level)).transpose() {
        Ok(warnings) => warnings.unwrap_or_default(),
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e, "param_check": level.map(|l| l.name())}));
            return None;
        }
    };
    let scope = match crate::control::request_scope_for_control(session, &req) {
        Ok(scope) => scope,
        Err(e) => {
            let _ = req.reply.send(json!({"ok": false, "error": e}));
            return None;
        }
    };
    let mut scratch = session.scratch();
    scratch.path.clone_from(&session.path);
    scratch.set_command_check(session.command_check());
    scratch.set_validation(preferences.validation);
    scratch.plugin_state.user.import_prompt = None;
    scratch.plugin_state.user.dialog_folders = None;
    scratch.plugin_state.defer_user_settings();
    scratch.disabled_plugins = session.disabled_plugins.clone();
    scratch.plugin_limits = session.plugin_limits;
    scratch.libraries = Arc::clone(&session.libraries);
    crate::print_face_ui::sync(&mut scratch, preferences);
    crate::dialogs_library::sync(&mut scratch, preferences);
    scratch.selection = session.selection.clone();
    if level.is_some() {
        scratch.param_check = solidcraft_engine::schema::ParamCheck::Off;
    }
    let (tx, prepared) = std::sync::mpsc::channel();
    #[cfg(test)]
    let gate = apply_gate.clone();
    let progress = progress_of(&req.ticket);
    let worker_progress = progress.clone();
    let worker_params = params.clone();
    let worker_scope = scope;
    let language = preferences.language.clone();
    let file_note = extracted_file_note(&params);
    let Some(done) = spawn(worker_scope, worker_progress.clone(), move || {
        let _language = solidcraft_ui_text::scope(&language);
        #[cfg(test)]
        if let Some(gate) = gate {
            let _ = gate.lock().ok().and_then(|g| g.recv().ok());
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if worker_progress.is_cancelled() {
                return Err("file operation cancelled".into());
            }
            scratch
                .run_copy_command("component.extract", &worker_params, |session| {
                    let out = session.execute("component.extract", &worker_params).map_err(|e| e.to_string())?;
                    if worker_progress.is_cancelled() {
                        return Err(format!("file operation cancelled; {file_note} may already have been written"));
                    }
                    let world = crate::open_meshing::session_world(session);
                    solidcraft_engine::kernel::for_each_on_threads(world.bodies.as_slice(), 16, |b| {
                        let _ = b.outline_bounds();
                    });
                    drop(world);
                    Ok(out)
                })
                .map(|out| (scratch.finish_background_work(), out))
        }))
        .unwrap_or_else(|_| {
            Err(format!("the extract operation failed; {file_note} may already have been written, and the current design is unchanged"))
        });
        let _ = tx.send(result);
        None
    }) else {
        let _ = req.reply.send(extract_component_reply(Err("could not start file operation".into()), level, param_warnings));
        return None;
    };
    req.ticket.computing(true);
    Some(ControlJob {
        label: label_for(&preferences.language, "component.extract"),
        req,
        work: Work::ExtractComponent { prepared, params, doc: session.doc.clone(), revision: session.revision, level, param_warnings, progress },
        done,
        started: crate::now_ms(),
        steps: None,
    })
}

/// Adopt (or refuse without re-running) a finished `Work::ExtractComponent` on its background tab.
#[cfg(not(target_arch = "wasm32"))]
fn finish_background_extract_component(
    slot: &mut crate::documents::DocSlot,
    preferences: &crate::prefs::Prefs,
    view_fov: f64,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    job: ControlJob,
) {
    let writes_file = work_writes_file(&job.work);
    if !job.req.ticket.back() {
        let _ = job.req.reply.send(stopped_reply(&job.label, writes_file));
        return;
    }
    let Work::ExtractComponent { prepared, params, doc, revision, level, param_warnings, .. } = job.work else {
        return;
    };
    let crate::documents::DocSlot { session, agent_chat, cam, big_operation, .. } = slot;
    if !shows_design(session, &doc) {
        let _ = job.req.reply.send(design_replaced_for(&job.label, writes_file));
        return;
    }
    let file_note = extracted_file_note(&params);
    if session.provisional {
        let _ = job.req.reply.send(extract_component_reply(
            Err(format!(
                "the design is still rebuilding after `{}` computed; {file_note} may already have been written, and the current design is unchanged",
                job.label
            )),
            level,
            param_warnings,
        ));
        return;
    }
    let scope = match crate::control::request_scope_for_control(session, &job.req) {
        Ok(scope) => scope,
        Err(error) => {
            let _ = job.req.reply.send(extract_component_reply(
                Err(format!("{error}; {file_note} may already have been written, and the current design is unchanged")),
                level,
                param_warnings,
            ));
            return;
        }
    };
    let same = Arc::ptr_eq(&session.doc, &doc);
    if !same || session.revision != revision {
        // Never re-run `component.extract`: its worker may already have written the file.
        let _ = job.req.reply.send(extract_component_reply(
            Err(format!(
                "the design changed while `{}` computed; {file_note} may already have been written, and the current design is unchanged",
                job.label
            )),
            level,
            param_warnings,
        ));
        return;
    }
    let design_before = session.design_revision();
    let locale = solidcraft_ui_text::Locale::for_language(&preferences.language);
    let label = label_for(&preferences.language, "component.extract");
    let result: Result<Value, String> = match prepared.try_recv() {
        Ok(Ok((made_session, out))) => {
            let was_empty = session.undo.len() <= 2 && crate::open_meshing::session_world(session).bodies.is_empty();
            let before = session.doc.clone();
            let chat_turn = job.req.chat_turn.as_ref();
            let chat = shared_chat.unwrap_or(agent_chat);
            let accepted = crate::agent_chat::with_tool_request_on(chat, session, chat_turn, |session| {
                session
                    .accept_computed(made_session)
                    .map_err(|e| format!("{e}; {file_note} may already have been written, and the current design is unchanged"))
            });
            if chat_turn.is_some() {
                chat.clear_model_changes();
            }
            accepted.map(|()| {
                if job.req.app_only
                    && let Some(scope) = scope.as_ref()
                {
                    crate::linked_source::remember_links_brought_in(&before.links, &session.doc.links, scope);
                }
                if was_empty
                    && session.active_sketch.is_none()
                    && session.undo.len() <= 2
                    && crate::open_meshing::session_world(session).bodies.len() == 1
                {
                    crate::control::fit_background_camera(session, cam, view_fov);
                }
                *big_operation = true;
                out
            })
        }
        Ok(Err(error)) => Err(error),
        Err(_) => Err(format!("the extract operation failed; {file_note} may already have been written, and the current design is unchanged")),
    };
    crate::issue_report::ticket::log_command("component.extract", &result, " on a background tab");
    match &result {
        Ok(_) => session.echo(tr!(locale, "ui.command_done", command = label.as_str())),
        Err(error) => session.echo(crate::friendly_error("component.extract", error)),
    }
    let mut reply = extract_component_reply(result, level, param_warnings);
    crate::control::say_revisions(&mut reply, design_before, session.design_revision());
    let _ = job.req.reply.send(reply);
}

/// Apply a completed background-tab `Work::BreakLink` job via `accept_commands`, or retry / fall
/// back cleanly when the background design moved concurrently (#35347). Returns `true` if a retry
/// worker was queued onto `slot.jobs.chat_jobs.job`.
#[allow(clippy::too_many_arguments)]
fn finish_background_break_link_job(
    slot: &mut crate::documents::DocSlot,
    bg: &mut crate::control::BackgroundContext<'_>,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    frame_watch: Option<&crate::frame_watch::Watch>,
    job: ControlJob,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> bool {
    if !job.req.ticket.back() {
        let _ = job.req.reply.send(stopped_reply(&job.label, false));
        return false;
    }
    let ControlJob { req, work, started, label, .. } = job;
    let Work::BreakLink { prepared, params, level, doc, revision, undo_len, path, tries, .. } = work else { return false };
    if !shows_design(&slot.session, &doc) {
        let _ = req.reply.send(design_replaced(&label));
        return false;
    }
    let worker = prepared.try_recv();
    let path_same = slot.session.path == path;
    let undo_same = slot.session.undo.len() == undo_len;
    let same = Arc::ptr_eq(&slot.session.doc, &doc) && slot.session.revision == revision && path_same && undo_same;
    let stale = match &worker {
        Ok(Ok(computed)) => !(path_same && undo_same && computed.is_current(&slot.session)),
        Ok(Err(_)) | Err(_) => !same,
    };
    if stale {
        if tries < MAX_TRIES && !slot.session.provisional {
            crate::plugins::apply_policy(&mut slot.session, bg.preferences);
            slot.session.set_validation(bg.preferences.validation);
            crate::print_face_ui::sync(&mut slot.session, bg.preferences);
            crate::dialogs_library::sync(&mut slot.session, bg.preferences);
            if let Some((work, done)) = start_break_link_worker(
                &slot.session,
                &req,
                params,
                level,
                quality,
                tries + 1,
                #[cfg(test)]
                apply_gate.clone(),
            ) {
                req.ticket.computing(false);
                slot.jobs.chat_jobs.job = Some(ControlJob { req, work, done, started, label, steps: None });
                return true;
            }
        }
        slot.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
        let _named = frame_watch.map(|fw| crate::frame_watch::background_request(fw, &req));
        let reply = crate::control::handle_background_slot(slot, bg, shared_chat, &req);
        let _ = req.reply.send(reply);
        return false;
    }
    #[cfg(feature = "usage-stats")]
    let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);
    let was_empty = slot.session.undo.len() <= 2 && slot.session.world_state().is_ok_and(|world| world.bodies.is_empty());
    let design_before = slot.session.design_revision();
    let result = match worker {
        Ok(Ok(computed)) => {
            let accepted = if req.chat_turn.is_some() {
                let chat = shared_chat.unwrap_or(&mut slot.agent_chat);
                let res = crate::agent_chat::with_tool_request_on(chat, &mut slot.session, req.chat_turn.as_ref(), |session| {
                    session.accept_commands(computed)
                });
                chat.clear_model_changes();
                res
            } else {
                slot.session.accept_commands(computed)
            };
            accepted.map_err(|e| e.to_string()).and_then(|replies| {
                replies.into_iter().last().map(|(_, reply)| reply).ok_or_else(|| "component.break_link returned no result".to_string())
            })
        }
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!("`{label}` ended without a result")),
    };
    slot.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
    crate::issue_report::ticket::log_command("component.break_link", &result, " on a background tab");
    let language = solidcraft_ui_text::Locale::for_language(&bg.preferences.language);
    match &result {
        Ok(v) => {
            if v.get("continuous").and_then(Value::as_bool) != Some(true) {
                let cmd_label = crate::agent_label::name_in(language, "component.break_link");
                slot.session.echo(tr!(language, "ui.command_done", command = cmd_label.as_str()));
            }
            if was_empty
                && slot.session.active_sketch.is_none()
                && slot.session.undo.len() <= 2
                && crate::open_meshing::session_world(&slot.session).bodies.len() == 1
            {
                crate::control::fit_background_camera(&slot.session, &mut slot.cam, bg.view_fov);
            }
            if let Some(mut to) = slot.session.camera.take()
                && to.is_valid()
            {
                to.up = slot.cam.up;
                slot.cam = to;
            }
        }
        Err(error) => {
            slot.session.echo(crate::friendly_error("component.break_link", error));
        }
    }
    let mut reply = match result {
        Ok(result) => json!({"ok": true, "result": result}),
        Err(error) => json!({"ok": false, "error": error}),
    };
    if let Some(level) = level {
        reply["param_check"] = json!(level.name());
    }
    crate::control::say_revisions(&mut reply, design_before, slot.session.design_revision());
    let _ = req.reply.send(reply);
    false
}

/// Maximum step count computed off-thread in one `Work::BackgroundSketchBatch` (matches
/// `MAX_UNDO = 200` so per-step document snapshots stay bounded in memory; larger batches run on
/// the existing background path).
const MAX_BACKGROUND_SKETCH_BATCH_STEPS: usize = 200;

/// Sorted allow-list of commands permitted inside an open sketch in `Work::BackgroundSketchBatch`
/// (in addition to `sketch.finish` and `sketch.finish_auto_constrain`, handled by the state
/// machine). Every command here changes or reads only design/sketch state that `Session::scratch`
/// copies and `Session::accept_computed` carries back; session-only commands (`sketch.auto_project`,
/// `sketch.copy`/`cut`/`paste`, `sketch.cancel`, file import/export, UI echoes) are omitted so any
/// newly added command stays on the existing path by default.
const BACKGROUND_SKETCH_BATCH_IN_SKETCH: &[&str] = &[
    "sketch.arc.center_point",
    "sketch.arc.tangent",
    "sketch.arc.three_point",
    "sketch.arc3d",
    "sketch.auto_constrain",
    "sketch.auto_constrain_from_datum",
    "sketch.blend_curve",
    "sketch.blend_curve3d",
    "sketch.break",
    "sketch.break_link",
    "sketch.brush_3d",
    "sketch.centerline",
    "sketch.chain",
    "sketch.chamfer.distance_angle",
    "sketch.chamfer.equal_distance",
    "sketch.chamfer.two_distance",
    "sketch.circle.center",
    "sketch.circle.three_point",
    "sketch.circle.three_tangent",
    "sketch.circle.two_point",
    "sketch.circle.two_tangent",
    "sketch.conic",
    "sketch.constrainer",
    "sketch.constraint.along_axis",
    "sketch.constraint.coincident",
    "sketch.constraint.collinear",
    "sketch.constraint.concentric",
    "sketch.constraint.curvature",
    "sketch.constraint.equal",
    "sketch.constraint.fix",
    "sketch.constraint.horizontal",
    "sketch.constraint.horizontal_vertical",
    "sketch.constraint.midpoint",
    "sketch.constraint.on_plane",
    "sketch.constraint.parallel",
    "sketch.constraint.perpendicular",
    "sketch.constraint.pierce",
    "sketch.constraint.polygon",
    "sketch.constraint.symmetry",
    "sketch.constraint.tangent",
    "sketch.constraint.vertical",
    "sketch.construction",
    "sketch.delete",
    "sketch.detach_point",
    "sketch.dimension",
    "sketch.dimension_text",
    "sketch.dimension_tolerance",
    "sketch.drag",
    "sketch.drag_end",
    "sketch.draw.dimensioned",
    "sketch.edit_ink",
    "sketch.edit_text",
    "sketch.ellipse",
    "sketch.equation_curve",
    "sketch.equation_curve.edit",
    "sketch.erase_ink",
    "sketch.extend",
    "sketch.fillet",
    "sketch.freeze_link",
    "sketch.glyphs",
    "sketch.group.close",
    "sketch.group.make",
    "sketch.group.open",
    "sketch.group.properties",
    "sketch.group.ungroup",
    "sketch.helix",
    "sketch.include_3d",
    "sketch.infinite",
    "sketch.inspect",
    "sketch.intersect",
    "sketch.intersection_curve",
    "sketch.isoparametric_curve",
    "sketch.line",
    "sketch.line.midpoint",
    "sketch.line3d",
    "sketch.link_visibility",
    "sketch.loose_ends",
    "sketch.loose_ends.tie",
    "sketch.merge_lines",
    "sketch.mirror",
    "sketch.move",
    "sketch.move3d",
    "sketch.move_ink",
    "sketch.move_point",
    "sketch.move_points",
    "sketch.offset",
    "sketch.offset.break",
    "sketch.options",
    "sketch.paste_ink",
    "sketch.pattern.circular",
    "sketch.pattern.rectangular",
    "sketch.point",
    "sketch.point.divide",
    "sketch.point3d",
    "sketch.polygon.circumscribed",
    "sketch.polygon.edge",
    "sketch.polygon.inscribed",
    "sketch.project",
    "sketch.project_to_surface",
    "sketch.rectangle.center",
    "sketch.rectangle.edge_center",
    "sketch.rectangle.rounded",
    "sketch.rectangle.three_point",
    "sketch.rectangle.two_point",
    "sketch.references",
    "sketch.remove_link",
    "sketch.repair_link",
    "sketch.replace",
    "sketch.resume_link",
    "sketch.scale",
    "sketch.scale_ink",
    "sketch.set_color",
    "sketch.slot.arc_center",
    "sketch.slot.arc_three_point",
    "sketch.slot.center_point",
    "sketch.slot.center_to_center",
    "sketch.slot.overall",
    "sketch.snap",
    "sketch.solve",
    "sketch.spline.control_knots",
    "sketch.spline.control_point",
    "sketch.spline.control_point_5",
    "sketch.spline.control_polygon",
    "sketch.spline.fit_point",
    "sketch.spline.fit_tolerance",
    "sketch.spline.handles",
    "sketch.spline.insert_point",
    "sketch.spline.remove_point",
    "sketch.spline.reset_handles",
    "sketch.spline.reverse",
    "sketch.spline3d",
    "sketch.spline3d.control_point",
    "sketch.spun_profile",
    "sketch.text",
    "sketch.toggle_diameter",
    "sketch.toggle_driven",
    "sketch.transform",
    "sketch.trim",
    "sketch.trim.path",
    "sketch.unlink_curve_group",
    "sketch.update_references",
];

/// Sorted allow-list of commands permitted outside an open sketch in `Work::BackgroundSketchBatch`
/// (in addition to `sketch.create` and `sketch.edit`, handled by the state machine). Every command
/// here either changes/reads only state carried over by `Session::scratch` + `Session::accept_computed`
/// or updates library picks via `library_picks::keep` on adoption (`material.assign`,
/// `appearance.assign`). Anything omitted — including any command added later — runs on the
/// existing background path instead.
const BACKGROUND_SKETCH_BATCH_OUTSIDE_SKETCH: &[&str] = &[
    "appearance.assign",
    "appearance.chain",
    "appearance.library",
    "appearance.list",
    "appearance.replace",
    "assembly.bom.item.set",
    "assembly.bom.renumber",
    "assembly.constraint.create",
    "assembly.constraint.edit",
    "assembly.intended_contact.add",
    "assembly.intended_contact.list",
    "assembly.intended_contact.remove",
    "assembly.mass_properties",
    "assembly.stability",
    "bend_note.delete",
    "bend_note.list",
    "bend_note.place",
    "body.collision",
    "body.edge_lines",
    "body.mass",
    "body.print_face",
    "body.print_faces",
    "body.remove_history",
    "body.rename",
    "body.repair",
    "body.triangle_edges",
    "browser.find",
    "browser.group",
    "browser.isolate",
    "browser.move",
    "browser.opacity",
    "browser.order",
    "browser.rename_group",
    "browser.reparent",
    "browser.show_all",
    "browser.show_hidden_at",
    "browser.toggle_planes",
    "browser.toggle_reference",
    "browser.ungroup",
    "browser.unisolate",
    "browser.visibility",
    "component.activate",
    "component.activate.parent",
    "component.capture_position",
    "component.copies",
    "component.copy_bodies",
    "component.create",
    "component.delete",
    "component.from_bodies",
    "component.hide_history",
    "component.link_mode",
    "component.list",
    "component.metadata",
    "component.metadata.set",
    "component.mirror",
    "component.move_bodies",
    "component.move_features",
    "component.move_sketches",
    "component.move_sketches.to_parts",
    "component.paste_new",
    "component.physical_override",
    "component.properties",
    "component.rename",
    "component.revert_position",
    "component.set_color",
    "component.set_link_parameters",
    "component.show_history",
    "component.unlock",
    "config.activate",
    "config.column",
    "config.configure",
    "config.preview",
    "config.rebuild_all",
    "config.row",
    "config.rule",
    "config.rules",
    "config.table",
    "config.update_from_design",
    "construct.axis",
    "construct.axis.edge",
    "construct.axis.normal_to_face",
    "construct.axis.through_cylinder",
    "construct.axis.two_planes",
    "construct.axis.two_points",
    "construct.plane",
    "construct.plane.along_path",
    "construct.plane.at_angle",
    "construct.plane.axis_point",
    "construct.plane.midplane",
    "construct.plane.offset",
    "construct.plane.perpendicular",
    "construct.plane.square_to_line",
    "construct.plane.tangent",
    "construct.plane.three_points",
    "construct.plane.two_edges",
    "construct.point",
    "construct.point.along_path",
    "construct.point.average",
    "construct.point.center",
    "construct.point.edge_plane",
    "construct.point.three_planes",
    "construct.point.two_edges",
    "construct.point.vertex",
    "contact.check",
    "contact.create",
    "contact.disable_all",
    "contact.edit",
    "contact.enable_all",
    "contact.enable_sets",
    "contact.list",
    "design_notes.clear",
    "design_notes.list",
    "design_notes.record",
    "document.certify_geometry",
    "document.metadata",
    "document.metadata.remove",
    "document.metadata.set",
    "document.units",
    "explode.create",
    "explode.delete",
    "explode.list",
    "explode.show",
    "expr.evaluate",
    "face.delete",
    "frame.cope",
    "frame.end_cap",
    "frame.end_plate",
    "frame.end_plate.inspect",
    "frame.end_plate.split",
    "frame.gusset",
    "frame.joint_plate",
    "frame.joint_plate.check",
    "frame.member",
    "frame.multi_trim",
    "frame.plate",
    "frame.profile.insert",
    "frame.profile.list",
    "frame.profile.properties",
    "frame.remove_member",
    "frame.rotate_member",
    "frame.trim",
    "gear.edit",
    "gear.insert",
    "inspect.center_of_mass",
    "inspect.check_body",
    "inspect.classify_points",
    "inspect.clearance",
    "inspect.compare",
    "inspect.control_net_check",
    "inspect.distance_to_body",
    "inspect.face_kernel_info",
    "inspect.fastener_rationalize",
    "inspect.free_occurrences",
    "inspect.hole_stacks",
    "inspect.holes",
    "inspect.machinability",
    "inspect.measure",
    "inspect.minimum_radius",
    "inspect.parameter_sweep",
    "inspect.parameter_variants",
    "inspect.silhouette",
    "inspect.socket_reach",
    "inspect.sweep_clearance",
    "inspect.terminals",
    "inspect.tolerance_stack",
    "joint.as_built",
    "joint.cam",
    "joint.create",
    "joint.delete",
    "joint.drive",
    "joint.dynamics",
    "joint.edit",
    "joint.find_limits",
    "joint.gear",
    "joint.inspect",
    "joint.limits",
    "joint.list",
    "joint.motion_link",
    "joint.origin",
    "joint.origin_frame",
    "joint.rack_pinion",
    "joint.reach",
    "joint.rigid_group",
    "joint.screw",
    "joint.solve",
    "joint.sweep",
    "material.assign",
    "material.contact",
    "material.delete",
    "material.edit",
    "material.inspect",
    "material.list",
    "material.properties.directional",
    "material.properties.validate",
    "mesh.convert",
    "mesh.reduce",
    "mesh.section_stack",
    "model.body_features",
    "model.control_net",
    "model.edges",
    "model.faces",
    "model.mesh",
    "model.select",
    "model.threads",
    "named_selection.apply",
    "named_selection.delete",
    "named_selection.list",
    "named_selection.rename",
    "named_selection.save",
    "named_selection.update",
    "note.add",
    "note.delete",
    "note.list",
    "note.update",
    "occurrence.align",
    "occurrence.bom_type",
    "occurrence.copy",
    "occurrence.drag",
    "occurrence.enable",
    "occurrence.ground",
    "occurrence.move",
    "occurrence.properties",
    "occurrence.reparent",
    "parameters.add",
    "parameters.change",
    "parameters.comment",
    "parameters.complete",
    "parameters.delete",
    "parameters.favorite",
    "parameters.graph",
    "parameters.group.assign",
    "parameters.group.create",
    "parameters.group.delete",
    "parameters.group.rename",
    "parameters.list",
    "parameters.move",
    "parameters.name_driven",
    "parameters.rename",
    "parameters.users",
    "parts.fastener",
    "parts.hole_size",
    "parts.insert",
    "parts.library",
    "parts.resize",
    "parts.seats",
    "plastic.assign_rule",
    "plastic.boss",
    "plastic.lip",
    "plastic.manage_rules",
    "plastic.rest",
    "plastic.rules",
    "plastic.snap_fit",
    "pulley.insert",
    "route.accept",
    "route.body",
    "route.check",
    "route.create",
    "route.delete",
    "route.edit",
    "route.list",
    "select.all",
    "select.boundary",
    "select.clear",
    "select.edge_loop",
    "select.invert",
    "select.parallel_edges",
    "select.same_look",
    "select.set",
    "select.sharp_edges",
    "selection.delete",
    "selection.get",
    "shaft_spline.insert",
    "sheet.bead",
    "sheet.bend_notes.add",
    "sheet.convert",
    "sheet.corner_join",
    "sheet.flange",
    "sheet.flat_pattern",
    "sheet.fold",
    "sheet.hardware",
    "sheet.hem",
    "sheet.jog",
    "sheet.manage_rules",
    "sheet.measure_body",
    "sheet.path_flange",
    "sheet.perforate",
    "sheet.recognize",
    "sheet.refold",
    "sheet.rule_library",
    "sheet.rules",
    "sheet.tab",
    "sheet.unfold",
    "sketch.break_link",
    "sketch.chain",
    "sketch.freeze_link",
    "sketch.glyphs",
    "sketch.inspect",
    "sketch.link_visibility",
    "sketch.loose_ends",
    "sketch.loose_ends.tie",
    "sketch.options",
    "sketch.redefine",
    "sketch.references",
    "sketch.remove_link",
    "sketch.repair_link",
    "sketch.replace",
    "sketch.resume_link",
    "sketch.set_color",
    "sketch.snap",
    "sketch.solve",
    "sketch.update_references",
    "solid.align",
    "solid.boundary_fill",
    "solid.bounding_solid",
    "solid.box",
    "solid.cell_grid",
    "solid.chamfer",
    "solid.coil",
    "solid.combine",
    "solid.cone",
    "solid.convert_blend",
    "solid.cylinder",
    "solid.dogbone",
    "solid.dome",
    "solid.draft",
    "solid.emboss",
    "solid.extrude",
    "solid.fillet",
    "solid.finger_joint",
    "solid.hole",
    "solid.living_hinge",
    "solid.loft",
    "solid.loft.handles",
    "solid.mirror",
    "solid.move",
    "solid.offset_face",
    "solid.parting_draft",
    "solid.pattern.circular",
    "solid.pattern.path",
    "solid.pattern.rectangular",
    "solid.pipe",
    "solid.press_pull",
    "solid.remove",
    "solid.replace_face",
    "solid.revolve",
    "solid.rib",
    "solid.scale",
    "solid.shell",
    "solid.solid_sweep",
    "solid.sphere",
    "solid.split_body",
    "solid.split_face",
    "solid.sweep",
    "solid.tab_slot",
    "solid.thread",
    "solid.torus",
    "solid.transform_face",
    "solid.vertex_chamfer",
    "solid.web",
    "solid.wedge",
    "surface.blend",
    "surface.boundary",
    "surface.chamfer",
    "surface.edit_face",
    "surface.extend",
    "surface.extrude",
    "surface.fair",
    "surface.fillet",
    "surface.from_net",
    "surface.inset",
    "surface.loft",
    "surface.loft.handles",
    "surface.match",
    "surface.midsurface",
    "surface.midsurface_analyze",
    "surface.morph",
    "surface.offset",
    "surface.offset_curve",
    "surface.patch",
    "surface.rebuild",
    "surface.reverse_normal",
    "surface.revolve",
    "surface.ruled",
    "surface.stitch",
    "surface.sweep",
    "surface.thicken",
    "surface.trim",
    "surface.tspline",
    "surface.tspline.attach",
    "surface.tspline.band",
    "surface.tspline.continue",
    "surface.tspline.detach",
    "surface.tspline.edge_order",
    "surface.tspline.fill",
    "surface.tspline.join",
    "surface.tspline.mark",
    "surface.tspline.merge",
    "surface.tspline.move_points",
    "surface.tspline.net",
    "surface.tspline.replace",
    "surface.tspline.split",
    "surface.tspline.weight",
    "surface.tspline.weight_range",
    "surface.unstitch",
    "surface.untrim",
    "timeline.add",
    "timeline.compute_all",
    "timeline.delete",
    "timeline.dependents",
    "timeline.edit",
    "timeline.group",
    "timeline.inspect",
    "timeline.move_many",
    "timeline.move_to_group",
    "timeline.redefine",
    "timeline.rename",
    "timeline.rename_group",
    "timeline.reorder",
    "timeline.reorder_many",
    "timeline.roll_to",
    "timeline.roll_to_end",
    "timeline.roll_to_start",
    "timeline.rollback",
    "timeline.step_back",
    "timeline.step_forward",
    "timeline.suppress",
    "timeline.ungroup",
    "weld.copy",
    "weld.create",
    "weld.delete",
    "weld.edit",
    "weld.execution_class",
    "weld.sequence",
    "weld.size_up_to",
    "weld.standard",
    "weld.status",
    "weld.suppress",
    "weld.symbol.delete",
    "weld.symbol.look",
    "weld.symbol.place",
    "weld.symbol.visibility",
    "weld.to_bodies",
];

fn agent_reply_outcome(reply: &Value) -> crate::operations::Outcome {
    // A batch stopped by a failing step answers `ok` with that step in `failed`.
    let failed_step = reply["result"]["failed"].as_object().map(|step| {
        let (command, error) = (step.get("command").and_then(Value::as_str), step.get("error").and_then(Value::as_str));
        error.map_or_else(|| "a step failed".to_string(), |e| command.map_or_else(|| e.to_string(), |c| crate::friendly_error(c, e)))
    });
    if let Some(why) = failed_step {
        crate::operations::Outcome::Failed(why)
    } else if reply["ok"] == true {
        crate::operations::Outcome::Done
    } else if reply["stopped"] == true {
        crate::operations::Outcome::Cancelled
    } else {
        crate::operations::Outcome::Failed(reply["error"].as_str().unwrap_or("failed").to_string())
    }
}

/// Whether `req` is a background-tab `engine.batch` that opens a sketch, new or not, and finishes
/// it (`sketch.create` or `sketch.edit ... sketch.finish`) using only commands known to carry over
/// through `Session::scratch` and `Session::accept_computed`. One whose `coalesce_edits` leaves a run
/// of edits to one rebuild stays on the window: the worker evaluates after every edit.
fn background_sketch_batch_request(
    session: &solidcraft_engine::Session,
    persist_design_present: bool,
    req: &ControlRequest,
) -> Option<(crate::control_params::Batch, Option<solidcraft_engine::schema::ParamCheck>)> {
    if cfg!(target_arch = "wasm32") || req.method != "engine.batch" || !session.takes_computed_context() {
        return None;
    }
    let level = crate::control::request_param_check(&req.method, &req.params).ok()?;
    let mut raw = req.params.clone();
    if let Some(o) = raw.as_object_mut() {
        o.remove("allow_paths");
        o.remove("design_folders");
        o.remove("allow_open_design");
        o.remove("param_check");
        o.remove("document");
    }
    if raw.get("discard").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let batch = crate::control_params::parse::<crate::control_params::Batch>(&raw).ok()?;
    if batch.commands.is_empty()
        || batch.commands.len() > MAX_BACKGROUND_SKETCH_BATCH_STEPS
        || batch.commands.len() > crate::control::MAX_BATCH
        || (persist_design_present && batch.commands.iter().any(|step| crate::control::save_command(step).is_some()))
        || crate::control::batch_refusal(&batch.commands).is_some()
        || (batch.coalesce_edits && (0..batch.commands.len()).any(|i| crate::control::defers_to_next_edit(&batch.commands, i, true)))
    {
        return None;
    }
    let effective_level = level.unwrap_or(session.param_check);
    if solidcraft_engine::batch_preflight::check(&batch.commands, effective_level, &["view.pick"]).is_some() {
        return None;
    }
    batch_finishes_a_sketch_for_worker(session, &batch.commands).then_some((batch, level))
}

fn batch_finishes_a_sketch_for_worker(session: &solidcraft_engine::Session, steps: &[Value]) -> bool {
    let given = |params: &Value, keys: &[&str]| keys.iter().any(|k| params.get(k).is_some_and(|v| !v.is_null()));
    // The sketch open at this step: whether it is one that was there before (`sketch.edit`).
    let mut open: Option<bool> = None;
    let mut finished = false;
    for step in steps {
        let Some(raw) = crate::control::command(step) else { return false };
        let Some(spec) = solidcraft_engine::find_command(raw) else { return false };
        let id = spec.id;
        let Ok(params) = crate::control::step_params(step) else { return false };
        if crate::control::background_only_refusal(id).is_some()
            || solidcraft_engine::plugin::resolve_call(session, id, &params).ok().flatten().is_some()
            || names_a_file(&params)
            || solidcraft_engine::control_pending::command_effect(id, &params) == solidcraft_control::Effect::WritesFile
        {
            return false;
        }
        if let Some(reopened) = open {
            if matches!(id, "sketch.finish" | "sketch.finish_auto_constrain") {
                // Finish with AutoConstrain leaves a reopened sketch's place in the timeline as it is:
                // that batch stays on the window thread.
                if reopened && id != "sketch.finish" {
                    return false;
                }
                if given(&params, &["live", "restore_marker"]) {
                    return false;
                }
                finished = true;
                open = None;
            } else if BACKGROUND_SKETCH_BATCH_IN_SKETCH.binary_search(&id).is_ok() && !given(&params, &["view", "live"]) {
                // Allowed in-sketch command whose effects carry over through `accept_computed`.
            } else {
                return false;
            }
        } else if id == "sketch.edit" {
            if given(&params, &["view", "live", "restore_marker"]) {
                return false;
            }
            open = Some(true);
        } else if id == "sketch.create" {
            if given(&params, &["view", "live", "activate_part"]) {
                return false;
            }
            open = Some(false);
        } else if BACKGROUND_SKETCH_BATCH_OUTSIDE_SKETCH.binary_search(&id).is_ok() && !given(&params, &["view", "live"]) {
            // Allowed outside-sketch command whose effects carry over through `accept_computed`.
        } else {
            return false;
        }
    }
    finished && open.is_none()
}

fn sync_background_batch_session(
    session: &mut solidcraft_engine::Session,
    preferences: &crate::prefs::Prefs,
    library_places: &crate::library_places::Places,
    cam_up: solidcraft_viewport::UpAxis,
) {
    crate::plugins::apply_policy(session, preferences);
    session.set_validation(preferences.validation);
    session.view_up_axis = cam_up;
    crate::print_face_ui::sync(session, preferences);
    crate::dialogs_library::sync(session, preferences);
    crate::library_picks::sync(session, preferences);
    crate::library_places::give(session, library_places);
}

#[allow(clippy::too_many_arguments)]
fn start_background_sketch_batch_worker(
    session: &solidcraft_engine::Session,
    language: &str,
    req: &ControlRequest,
    batch: crate::control_params::Batch,
    level: Option<solidcraft_engine::schema::ParamCheck>,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    tries: u8,
    #[cfg(test)] gate: Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> Option<(Work, Receiver<Option<Value>>, Arc<Steps>)> {
    let scope = crate::control::request_scope_for_control(session, req).ok()?;
    // `takes_computed_context` already excludes sessions with an active Section Analysis, so
    // `copy` never drops section state and does not call `cut_as` (which advances `revision` on
    // the source snapshot and would break `is_current`).
    let mut copy = session.scratch();
    copy.path.clone_from(&session.path);
    copy.set_background_checks(false);
    copy.settle_feature_checks(true);
    if let Some(level) = level {
        copy.param_check = level;
    }
    let step_cmds: Vec<(String, Value)> = batch
        .commands
        .iter()
        .filter_map(|step| {
            let cmd = crate::control::command(step)?;
            let params = crate::control::step_params(step).unwrap_or_else(|_| json!({}));
            Some((cmd.to_string(), params))
        })
        .collect();
    let steps = Steps::new_for(language, &req.params, &step_cmds, 0);
    let counting = steps.clone();
    let (tx, prepared) = std::sync::mpsc::channel();
    let progress = progress_of(&req.ticket);
    let warm_progress = progress.clone();
    let reported = progress.clone();
    let work_batch = batch.clone();
    let timed = work_batch.profile || work_batch.timings;
    let done = spawn(scope, progress, move || {
        #[cfg(test)]
        if let Some(gate) = gate
            && let Ok(guard) = gate.lock()
        {
            let _ = guard.recv();
        }
        let computed = copy.compute_batch(&work_batch.commands, work_batch.coalesce_parameters, timed, work_batch.profile, &counting.now);
        if computed.failed.is_none() || !work_batch.rollback {
            let _ = warm_plugin_display(&computed.prepared, quality, &warm_progress);
        }
        let _ = tx.send(computed);
        None
    })?;
    Some((
        Work::BackgroundSketchBatch {
            prepared,
            batch,
            level,
            doc: session.doc.clone(),
            revision: session.revision,
            undo_len: session.undo.len(),
            path: session.path.clone(),
            tries,
            progress: reported,
        },
        done,
        steps,
    ))
}

fn is_computed_batch_stale(
    session: &solidcraft_engine::Session,
    doc: &Arc<solidcraft_engine::doc::Document>,
    revision: u64,
    undo_len: usize,
    path: &Option<String>,
    rollback: bool,
    worker: &Result<solidcraft_engine::ComputedBatch, TryRecvError>,
) -> bool {
    let path_same = session.path == *path;
    let undo_same = session.undo.len() == undo_len;
    let same = Arc::ptr_eq(&session.doc, doc) && session.revision == revision && path_same && undo_same;
    match worker {
        Ok(computed) => {
            if computed.failed.is_none() || !rollback {
                !(path_same && undo_same && session.takes_computed_context() && computed.prepared.is_current(session))
            } else {
                !(same && session.takes_computed_context())
            }
        }
        Err(_) => !same,
    }
}

fn format_batch_reply(result: &Result<Value, String>, level: Option<solidcraft_engine::schema::ParamCheck>) -> Value {
    let mut reply = match result {
        Ok(res) => json!({"ok": true, "result": res}),
        Err(error) => json!({"ok": false, "error": error}),
    };
    if let Some(level) = level {
        reply["param_check"] = json!(level.name());
    }
    reply
}

fn failed_batch_body(idx: usize, cmd: Option<String>, error: String, results: Vec<Value>, rolled_back: bool) -> Value {
    json!({
        "completed": idx,
        "results": results,
        "failed": {"index": idx, "command": cmd, "error": error},
        "undone": if rolled_back { idx } else { 0 },
        "rolled_back": rolled_back,
    })
}

fn finalize_computed_batch(
    computed: solidcraft_engine::ComputedBatch,
    rollback: bool,
    timed: bool,
    accept: impl FnOnce(solidcraft_engine::ComputedCommands) -> solidcraft_engine::Result<Vec<(String, Value)>>,
    step_notes: &mut Vec<(String, Result<Value, String>)>,
) -> Result<(Value, bool, bool), String> {
    match (computed.failed, rollback) {
        (Some((idx, cmd, error)), true) => {
            for (step_id, step_reply) in computed.prepared.replies() {
                step_notes.push((step_id.to_owned(), Ok(step_reply.clone())));
            }
            if let Some(ref c) = cmd {
                step_notes.push((c.clone(), Err(error.clone())));
            }
            Ok((
                crate::control::with_timings(failed_batch_body(idx, cmd, error, computed.results, true), timed, computed.timings, computed.total_ms),
                false,
                false,
            ))
        }
        (failed, _) => match accept(computed.prepared) {
            Ok(replies) => {
                for (step_id, step_reply) in replies {
                    step_notes.push((step_id, Ok(step_reply)));
                }
                let (body, check_failing) = match failed {
                    Some((idx, cmd, error)) => {
                        if let Some(ref c) = cmd {
                            step_notes.push((c.clone(), Err(error.clone())));
                        }
                        (failed_batch_body(idx, cmd, error, computed.results, false), false)
                    }
                    None => (json!({"completed": computed.completed, "results": computed.results, "undone": 0}), true),
                };
                Ok((crate::control::with_timings(body, timed, computed.timings, computed.total_ms), check_failing, true))
            }
            Err(e) => Err(e.to_string()),
        },
    }
}

fn finish_batch_timings_and_failing(
    session: &solidcraft_engine::Session,
    failing_before: &solidcraft_engine::batch_failing::Before,
    computed_res: Result<(Value, bool, bool), String>,
) -> (Result<Value, String>, bool) {
    match computed_res {
        Ok((body, check_failing, adopted)) => (Ok(if check_failing { failing_before.add_to(session, body) } else { body }), adopted),
        Err(err) => (Err(err), false),
    }
}

/// Apply a completed background-tab `Work::BackgroundSketchBatch` job via `accept_commands`, or
/// retry / fall back cleanly when the background design changed meanwhile. Returns `true` if a
/// retry worker was queued onto `slot.jobs.chat_jobs.job`.
#[allow(clippy::too_many_arguments)]
fn finish_background_sketch_batch_slot(
    slot: &mut crate::documents::DocSlot,
    bg: &mut crate::control::BackgroundContext<'_>,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    frame_watch: Option<&crate::frame_watch::Watch>,
    job: ControlJob,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
    #[cfg(test)] apply_gate: &Option<Arc<std::sync::Mutex<Receiver<()>>>>,
) -> bool {
    if !job.req.ticket.back() {
        let _ = job.req.reply.send(stopped_reply(&job.label, false));
        return false;
    }
    let ControlJob { req, work, started, label, .. } = job;
    let Work::BackgroundSketchBatch { prepared, batch, level, doc, revision, undo_len, path, tries, .. } = work else {
        return false;
    };
    if !shows_design(&slot.session, &doc) {
        let _ = req.reply.send(design_replaced(&label));
        return false;
    }
    let worker = prepared.try_recv();
    let stale = is_computed_batch_stale(&slot.session, &doc, revision, undo_len, &path, batch.rollback, &worker);
    if stale {
        if tries < MAX_TRIES && slot.session.takes_computed_context() && !slot.session.provisional {
            sync_background_batch_session(&mut slot.session, bg.preferences, bg.library_places, slot.cam.up);
            if let Some((work, done, steps)) = start_background_sketch_batch_worker(
                &slot.session,
                &bg.preferences.language,
                &req,
                batch,
                level,
                quality,
                tries + 1,
                #[cfg(test)]
                apply_gate.clone(),
            ) {
                req.ticket.computing(false);
                slot.jobs.chat_jobs.job = Some(ControlJob { req, work, done, started, label, steps: Some(steps) });
                return true;
            }
        }
        slot.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
        let _named = frame_watch.map(|fw| crate::frame_watch::background_request(fw, &req));
        let reply = crate::control::handle_background_slot(slot, bg, shared_chat, &req);
        let _ = req.reply.send(reply);
        return false;
    }
    let Ok(mut computed) = worker else {
        let _ = req.reply.send(json!({"ok": false, "error": format!("`{label}` ended without a result")}));
        return false;
    };
    #[cfg(feature = "usage-stats")]
    let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);
    let timed = batch.profile || batch.timings;
    let failing_before = std::mem::replace(&mut computed.failing_before, solidcraft_engine::batch_failing::Before::read(&slot.session));
    let brought_in = req
        .app_only
        .then(|| crate::control::request_scope_for_control(&slot.session, &req).ok().flatten().map(|scope| (slot.session.doc.links.clone(), scope)))
        .flatten();
    let was_empty = slot.session.undo.len() <= 2 && slot.session.world_state().is_ok_and(|world| world.bodies.is_empty());
    computed.prepared.keep_live_selection(&slot.session);
    let mut step_notes: Vec<(String, Result<Value, String>)> = Vec::new();
    let batch_res = finalize_computed_batch(
        computed,
        batch.rollback,
        timed,
        |prepared| {
            if req.chat_turn.is_some() {
                let chat = shared_chat.unwrap_or(&mut slot.agent_chat);
                let res = crate::agent_chat::with_tool_request_on(chat, &mut slot.session, req.chat_turn.as_ref(), |session| {
                    session.accept_commands(prepared)
                });
                chat.clear_model_changes();
                res
            } else {
                slot.session.accept_commands(prepared)
            }
        },
        &mut step_notes,
    );
    let (result, adopted) = finish_batch_timings_and_failing(&slot.session, &failing_before, batch_res);
    // A dry run's client puts the design back: what the app keeps for the user stays as it was.
    if adopted && !batch.dry_run {
        for (step_id, step_res) in &step_notes {
            if let Ok(v) = step_res {
                if crate::library_places::writes(step_id) {
                    crate::library_places::adopt(&slot.session, bg.library_places);
                } else if crate::library_picks::takes(step_id)
                    && let Ok(starred_look) = crate::library_picks::keep(bg.preferences, step_id, v)
                {
                    bg.starred_look |= starred_look;
                }
            }
        }
    }
    for (step_id, step_res) in &step_notes {
        crate::control::note_background_command(&mut slot.session, &mut slot.sketch_last_views, &bg.preferences.language, step_id, step_res);
    }
    if let Some((before, scope)) = brought_in {
        crate::linked_source::remember_links_brought_in(&before, &slot.session.doc.links, &scope);
    }
    slot.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
    if result.is_ok() {
        if was_empty
            && slot.session.active_sketch.is_none()
            && slot.session.undo.len() <= 2
            && crate::open_meshing::session_world(&slot.session).bodies.len() == 1
        {
            crate::control::fit_background_camera(&slot.session, &mut slot.cam, bg.view_fov);
        }
        if let Some(mut to) = slot.session.camera.take()
            && to.is_valid()
        {
            to.up = slot.cam.up;
            slot.cam = to;
        }
        slot.session.plugin_state.view_camera = Some(solidcraft_viewport::Camera { fov: bg.view_fov, ..slot.cam });
    }
    let _ = req.reply.send(format_batch_reply(&result, level));
    false
}

impl SolveApp {
    /// Apply a `Work::BackgroundSketchBatch` job whose owning tab was switched to the foreground
    /// while the worker ran, without re-evaluating its steps on the window thread.
    fn finish_background_sketch_batch_foreground(&mut self, ctx: &egui::Context, job: ControlJob, target: JobTarget) {
        if (self.file_load_holds() || self.file_picker.is_some() || self.saving.is_some() || crate::edit_in_place::saving_finish_host(self))
            && job.req.ticket.wait_again()
        {
            match target {
                JobTarget::App => self.control_held.push_front(job.req),
                JobTarget::Chat => self.chat_jobs.held.push_front(job.req),
            }
            return;
        }
        if !job.req.ticket.back() {
            crate::operations::ended(self, "agent", crate::operations::Outcome::Cancelled);
            let _ = job.req.reply.send(stopped_reply(&job.label, false));
            return;
        }
        let ControlJob { req, work, started, label, .. } = job;
        let Work::BackgroundSketchBatch { prepared, batch, level, doc, revision, undo_len, path, tries, .. } = work else {
            return;
        };
        if !shows_design(&self.session, &doc) {
            let reply = design_replaced(&label);
            crate::operations::ended(self, "agent", agent_reply_outcome(&reply));
            let _ = req.reply.send(reply);
            return;
        }
        let worker = prepared.try_recv();
        let stale = is_computed_batch_stale(&self.session, &doc, revision, undo_len, &path, batch.rollback, &worker);
        if stale {
            if tries < MAX_TRIES && self.session.takes_computed_context() && !self.session.provisional {
                let cam_up = self.cam.up;
                sync_background_batch_session(&mut self.session, &self.preferences, &self.library_places, cam_up);
                let quality = crate::prefs::drawn_quality(self);
                #[cfg(test)]
                let gate = self.apply_gate.clone();
                if let Some((work, done, steps)) = start_background_sketch_batch_worker(
                    &self.session,
                    &self.preferences.language,
                    &req,
                    batch,
                    level,
                    quality,
                    tries + 1,
                    #[cfg(test)]
                    gate,
                ) {
                    req.ticket.computing(false);
                    let next = ControlJob { req, work, done, started, label, steps: Some(steps) };
                    match target {
                        JobTarget::App => self.control_job = Some(next),
                        JobTarget::Chat => self.chat_jobs.job = Some(next),
                    }
                    return;
                }
            }
            self.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
            let mut req = req;
            let (tap, tapped) = std::sync::mpsc::channel();
            let reply_to = std::mem::replace(&mut req.reply, tap);
            self.run_control(ctx, req);
            self.agent_replies.push((tapped, reply_to));
            self.forward_agent_replies();
            return;
        }
        let Ok(mut computed) = worker else {
            let error = format!("`{label}` ended without a result");
            crate::operations::ended(self, "agent", crate::operations::Outcome::Failed(error.clone()));
            let _ = req.reply.send(json!({"ok": false, "error": error}));
            return;
        };
        #[cfg(feature = "usage-stats")]
        let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);
        let timed = batch.profile || batch.timings;
        let failing_before = std::mem::replace(&mut computed.failing_before, solidcraft_engine::batch_failing::Before::read(&self.session));
        let revision_before = self.session.revision;
        let selected_before = self.session.selection.clone();
        let was_empty = self.session.undo.len() <= 2 && self.session.world_state().is_ok_and(|world| world.bodies.is_empty());
        self.docs.camera_recalled = false;
        computed.prepared.keep_live_selection(&self.session);
        let chat_turn = req.chat_turn.clone();
        let mut step_notes: Vec<(String, Result<Value, String>)> = Vec::new();
        let batch_res = finalize_computed_batch(
            computed,
            batch.rollback,
            timed,
            |prepared| crate::agent_chat::with_tool_request(self, chat_turn.as_ref(), |app| app.session.accept_commands(prepared)),
            &mut step_notes,
        );
        let (result, adopted) = finish_batch_timings_and_failing(&self.session, &failing_before, batch_res);
        // As in a background tab: a dry run leaves what the app keeps for the user as it was.
        if adopted && !batch.dry_run {
            for (step_id, step_res) in &step_notes {
                if let Ok(v) = step_res {
                    if crate::library_places::writes(step_id) {
                        crate::library_places::adopt(&self.session, &mut self.library_places);
                    } else if crate::library_picks::takes(step_id)
                        && let Ok(starred_look) = crate::library_picks::keep(&mut self.preferences, step_id, v)
                    {
                        if starred_look {
                            crate::render_workspace::library::favorites_changed(self);
                        }
                        crate::library_picks::sync(&mut self.session, &self.preferences);
                    }
                }
            }
        }
        let language = self.preferences.language.clone();
        for (step_id, step_res) in &step_notes {
            crate::control::note_background_command(&mut self.session, &mut self.sketch_last_views, &language, step_id, step_res);
        }
        self.big_operation |= crate::now_ms() - started >= crate::recovery_ui::BIG_OPERATION_MS;
        // Sync foreground view/workspace state without calling `after_command("engine.batch", ...)`,
        // which would echo an extra "Batch done" line into the design log (including after a failed
        // rolled-back batch).
        self.drop_stale_undo(revision_before);
        if self.session.revision != revision_before {
            crate::timeline::stop_playback(self);
        }
        if self.session.selection != selected_before {
            self.tree.clear_folder_pick();
            let selection = crate::render_workspace::object_selection(self);
            if crate::render_workspace::active(self) {
                crate::render_workspace::selection_editor(self, &selection);
            } else {
                self.render_workspace.view.selection = selection;
            }
        }
        crate::sketch_view::consume_finishes(self);
        crate::brush_3d::forget_picks(self);
        let _ = crate::sketch_view::sync(self);
        crate::sketch_view::project(self);
        if crate::workspace::sheet_scope(self) {
            crate::workspace::sync_context(self);
        }
        crate::sheet_views::drop_deleted(self);
        crate::drawing_sheet_page::retire_closed(self);
        if self.session.active_sketch.is_none() && self.ui.tab == "SKETCH" {
            self.tool = None;
        }
        crate::workspace::sync_context(self);
        if result.is_ok()
            && was_empty
            && self.session.forms_prototype.is_none()
            && !self.docs.camera_recalled
            && self.session.active_sketch.is_none()
            && self.session.undo.len() <= 2
            && crate::open_meshing::session_world(&self.session).bodies.len() == 1
        {
            self.fit_view();
        }
        let reply = format_batch_reply(&result, level);
        crate::operations::ended(self, "agent", agent_reply_outcome(&reply));
        let _ = req.reply.send(reply);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn plugin_own_undo_uses_live_worker_history_and_refuses_a_user_step() {
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.join("own-undo");
        std::fs::create_dir_all(&dir).unwrap();
        let write = |command: &str| {
            let (package, version) = solidcraft_engine::plugin::API.rsplit_once('@').unwrap();
            let source = include_str!("plugin_menu_fixture.wat")
                .replace("PLUGIN_PACKAGE", package)
                .replace("PLUGIN_VERSION", version)
                .replace("i32.const 9", &format!("i32.const {}", command.len()))
                .replace("solid.box", command);
            std::fs::write(dir.join("plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            std::fs::write(
                dir.join("plugin.json"),
                json!({
                    "id":"own-undo", "name":"Own Undo", "version":"1",
                    "capabilities":["commands@0.1", "undo-own@0.1"],
                    "runtime":{"module":"plugin.wasm", "commands":["solid.box", "plugin.undo_own"],
                        "entries":[{"name":"run", "effect":"edit", "input_schema":{"type":"object"}}]}
                })
                .to_string(),
            )
            .unwrap();
        };
        let invoke = |h: &mut crate::scenario::Harness, params: Value| {
            let inspected = h.app.session.execute("plugin.inspect", &json!({"path":dir})).unwrap();
            let (req, reply) = ControlRequest::new(
                "engine.execute",
                json!({"command":"plugin.run", "params":{
                    "path":dir, "approval":inspected["approval"], "entry":"run", "params":params
                }}),
            );
            assert!(req.ticket.take());
            assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            reply.try_recv().unwrap()
        };
        let dims = json!({"length":10,"width":10,"height":10});
        h.app.run("solid.box", dims.clone()).unwrap();
        let user_doc = h.app.session.doc.clone();
        write("solid.box");
        assert_eq!(invoke(&mut h, dims.clone())["ok"], true);
        let plugin_doc = h.app.session.doc.clone();
        // A step of the user's, undone before: Redo brings back both, the plugin's first.
        h.app.run("solid.box", dims.clone()).unwrap();
        let later_doc = h.app.session.doc.clone();
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, plugin_doc);
        write("plugin.undo_own");
        let reply = invoke(&mut h, json!({}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(h.app.session.doc, user_doc);
        assert_eq!(h.app.session.undo.len(), 1);
        assert_eq!(h.app.session.redo.len(), 2);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, plugin_doc);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc, later_doc);
        let before = h.app.session.doc.clone();
        let reply = invoke(&mut h, json!({}));
        assert_eq!(reply["ok"], false, "{reply}");
        assert!(reply["error"].to_string().contains("the latest step does not belong to this plugin"), "{reply}");
        assert_eq!(h.app.session.doc, before);
        assert_eq!(h.app.session.undo.len(), 3);
    }

    /// An entry that undoes its step and writes into its panel in the same run: the panel shows it
    /// with the undo, and keeps what it had when the undo is refused.
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn plugin_own_undo_takes_the_panel_data_of_its_run() {
        use solidcraft_engine::plugin::ui::UiValue;
        let mut h = crate::scenario::Harness::new();
        let dir = h.dir.join("own-undo");
        std::fs::create_dir_all(&dir).unwrap();
        h.app.session.plugin_state.plugins_dir = Some(h.dir.clone());
        let write = |command: &str, args: &str, state: &str| {
            let manifest = json!({"id":"own-undo","name":"Own Undo","version":"1","capabilities":["commands@0.2","ui@0.1","undo-own@0.1"],"runtime":{
                "module":"plugin.wasm","commands":["solid.box","plugin.undo_own"],
                "limits":{"fuel":1000000,"memory_mib":2,"deadline_ms":5000},
                "entries":[{"name":"make","effect":"edit","input_schema":{"type":"object","properties":{
                    "panel":{"type":"string"},"event":{"type":"string"},"path":{"type":"string"},"row":{"type":["string","null"]},"value":{"type":["object","string","null"]}
                }}}],
                "ui":{"ui_version":1,"panels":[{"id":"jobs","title":"Jobs","zones":["bottom"],"layout":{"root":0,"nodes":[{"widget":{"table":{
                    "bind":"/jobs","row_id":"id","columns":[{"key":"state","label":"state","unit":null}],"select":"single","on_select":"make","on_edit":"make"
                }}}]}}],"workspaces":[]}
            }});
            let (package, version) = solidcraft_engine::plugin::API.split_once('@').unwrap();
            let source = include_str!("../../craft-plugin-wasm/src/ui_fixture.wat")
                .replace("__PACKAGE__", package)
                .replace("__VERSION__", version)
                .replace("__COMMAND__", command)
                .replace("__COMMAND_LEN__", &command.len().to_string())
                .replace("__ARGS__", &args.replace('"', "\\\""))
                .replace("__ARGS_LEN__", &args.len().to_string())
                .replace("\"ready\"", &format!("\"{state}\""));
            std::fs::write(dir.join("plugin.json"), manifest.to_string()).unwrap();
            std::fs::write(dir.join("plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        };
        let invoke = |h: &mut crate::scenario::Harness| {
            let inspected = h.app.session.execute("plugin.inspect", &json!({"path":dir})).unwrap();
            let params = json!({"path":dir, "approval":inspected["approval"], "entry":"make", "params":{}});
            let (req, reply) = ControlRequest::new("engine.execute", json!({"command":"plugin.run", "params":params}));
            assert!(req.ticket.take());
            assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            reply.try_recv().unwrap()
        };
        let state = |h: &crate::scenario::Harness| {
            let panels = h.app.session.plugin_panels();
            let mut data = panels.iter().find(|p| p.plugin == "own-undo")?.data.clone();
            // The window shows what a run wrote from its next frame on; no frame is drawn here.
            data.merge_frame();
            data.get("/jobs/0/state").cloned()
        };
        let dims = json!({"length":10,"width":10,"height":10});
        let empty = h.app.session.doc.clone();
        write("solid.box", &dims.to_string(), "built");
        let reply = invoke(&mut h);
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(state(&h), Some(UiValue::Text("built".into())));
        write("plugin.undo_own", "{}", "again");
        let reply = invoke(&mut h);
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(h.app.session.doc, empty);
        assert_eq!(state(&h), Some(UiValue::Text("again".into())));
        // The newest step is the user's now: nothing of the run is kept.
        h.app.run("solid.box", dims).unwrap();
        write("plugin.undo_own", "{}", "never");
        let reply = invoke(&mut h);
        assert_eq!(reply["ok"], false, "{reply}");
        assert_ne!(state(&h), Some(UiValue::Text("never".into())));
    }

    /// A background tab's dry run follows the preferences changed since the tab's last command.
    #[test]
    fn a_background_copy_takes_the_preferences_of_now() {
        use solidcraft_engine::kernel::Validation;
        let mut session = solidcraft_engine::Session::default();
        let mut prefs = crate::prefs::Prefs::default();
        session.set_validation(prefs.validation);
        crate::print_face_ui::sync(&mut session, &prefs);
        assert_ne!(prefs.validation, Validation::Off);
        prefs.validation = Validation::Off;
        prefs.keep_print_faces = !prefs.keep_print_faces;
        prefs.appearance_library = "looks.json".into();
        let copy = super::background_copy(&session, &prefs);
        assert_eq!(copy.validation(), Validation::Off);
        assert_eq!(copy.keep_print_faces, prefs.keep_print_faces);
        assert_eq!(copy.appearance_library.as_deref(), Some("looks.json"));
        assert_ne!(session.validation(), Validation::Off, "the tab's own session is not changed");
    }

    /// A computing batch is one row of the operations panel; its tooltip and `next` list the
    /// steps still to come (at most [`MAX_NEXT_SHOWN`]) and move up as the batch advances.
    #[test]
    fn a_computing_batch_is_one_row_listing_its_next_steps() {
        let mut h = crate::scenario::Harness::new();
        let hole = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 10, -1], "axis": [0, 0, 1], "radius": 3, "height": 20, "operation": "cut"}});
        let request = json!({"commands": (0..20).map(|i| hole(20.0 + 3.0 * f64::from(i))).collect::<Vec<_>>()});
        let commands = ahead_commands("engine.batch", &request);
        assert_eq!(commands.len(), 20);
        let steps = Steps::new(&h.app, &request, &commands);
        let (req, _reply) = ControlRequest::new("engine.batch", request);
        // The worker never answers: the batch stays where the test puts it.
        let (_worker, done) = std::sync::mpsc::channel();
        h.app.control_job = Some(ControlJob {
            req,
            work: Work::Answer { inspection: None, writes_file: false, file_copy_uid: None },
            done,
            started: 0.0,
            label: String::new(),
            steps: Some(steps.clone()),
        });
        let rows = |h: &mut crate::scenario::Harness| {
            let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
            listed["operations"].as_array().unwrap().clone()
        };
        for (running, first, count) in [(6, 7, MAX_NEXT_SHOWN), (19, 20, 1), (20, 0, 0)] {
            steps.now.store(running, Ordering::Relaxed);
            let rows = rows(&mut h);
            assert_eq!(rows.len(), 1, "a batch is one operation: {rows:?}");
            assert_eq!(rows[0]["steps"], json!({"done": running - 1, "total": 20}));
            let next = rows[0]["next"].as_array().unwrap();
            assert_eq!(next.len(), count, "running step {running}: {next:?}");
            assert!(next.iter().all(|n| n.as_str().is_some_and(|n| !n.is_empty() && !n.contains('.'))), "{next:?}");
            let numbers: Vec<_> =
                crate::operations::current(&h.app).iter().find(|r| r.key == "agent").unwrap().next.iter().map(|(n, _)| *n).collect();
            assert_eq!(numbers, (first..first + count).collect::<Vec<_>>());
        }
        // A step that can't be computed ahead ends the prefix, but the steps after it still come.
        let box_step = json!({"command": "solid.box", "params": {"corner": [0, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "join"}});
        let mixed = json!({"commands": [box_step, {"command": "file.import", "params": {"path": "in.step"}}, hole(20.0)]});
        let commands = ahead_commands("engine.batch", &mixed);
        assert_eq!(commands.len(), 1, "only the box is computed ahead: {commands:?}");
        let steps = Steps::new(&h.app, &mixed, &commands);
        let (req, _reply) = ControlRequest::new("engine.batch", mixed);
        let (_worker, done) = std::sync::mpsc::channel();
        h.app.control_job = Some(ControlJob {
            req,
            work: Work::Answer { inspection: None, writes_file: false, file_copy_uid: None },
            done,
            started: 0.0,
            label: String::new(),
            steps: Some(steps.clone()),
        });
        steps.now.store(1, Ordering::Relaxed);
        let rows = rows(&mut h);
        assert_eq!(rows[0]["steps"], json!({"done": 0, "total": 3}));
        let next = rows[0]["next"].as_array().unwrap();
        assert_eq!(next.len(), 2, "the import and the hole: {next:?}");
        assert!(next.iter().all(|n| n.as_str().is_some_and(|n| !n.is_empty())), "{next:?}");
    }

    #[test]
    fn point_reads_keep_the_build_direction_on_a_worker() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Plate"})).unwrap();
        s.execute("inspect.overhang", &json!({"direction":[0,0,-1]})).unwrap();
        let params = json!({"body":"Plate","at":[5,5,2],"values":["overhang"]});
        let mut copy = copy_session_for_read(&s, "inspect.value_at", &params);
        let r = copy.execute("inspect.value_at", &params).unwrap();
        assert_eq!(r["overhang_deg"], 90.0);
        assert_eq!(r["on_build_plate"], true);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn point_reads_keep_the_build_direction_in_both_batch_workers() -> Result<(), Box<dyn std::error::Error>> {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session.execute("solid.box", &json!({"length":10,"width":10,"height":2,"body_name":"Plate"}))?;
        h.app.session.execute("inspect.overhang", &json!({"direction":[0,0,-1]}))?;
        h.app.session.settle_feature_checks(true);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let read = json!({"command":"inspect.value_at","params":{"body":"Plate","at":[5,5,2],"values":["overhang"]}});
        for discard in [false, true] {
            let request = json!({"commands":[read],"rollback":true,"discard":discard});
            let (left, reply) = offload(&mut h, &request);
            assert!(left.is_none());
            if discard {
                assert_eq!(h.app.control_answering.len(), 1);
                h.app.finish_control_answers_for_test()?;
            } else {
                worker_done(&mut h.app);
                h.app.poll_control_jobs(&h.ctx);
            }
            let got = reply.try_recv()?;
            let point = &got["result"]["results"][0];
            assert_eq!(point["overhang_deg"], 90.0, "discard {discard}: {got}");
            assert_eq!(point["on_build_plate"], true, "discard {discard}: {got}");
        }
        Ok(())
    }

    /// A part that a drag or a previewed motion shows elsewhere is read there, on a copy too.
    #[test]
    fn a_part_moved_on_screen_only_is_read_where_it_shows() {
        let mut s = solidcraft_engine_app::session();
        for (id, p) in [
            ("component.create", json!({"name": "Part"})),
            ("solid.box", json!({"length": 10, "width": 10, "height": 10})),
            ("component.activate", json!({"component": "root"})),
        ] {
            s.execute(id, &p).unwrap();
        }
        let placed = |s: &solidcraft_engine::Session| format!("{:?}", s.world_state().unwrap().bodies[0].mesh_bounds());
        let at = placed(&s);
        let (id, mut pose) = s.doc.occurrences.first().map(|o| (o.id, o.transform)).unwrap();
        pose[3][0] += 50.0;
        s.drag_preview = Some(solidcraft_engine::DragPreview { design: s.doc.clone(), moves: [(id, pose)].into() });
        assert_ne!(placed(&s), at);
        for read in [
            "model.edges",
            "model.faces",
            "model.select",
            "inspect.machinability",
            "inspect.undercuts",
            "inspect.center_of_mass",
            "inspect.value_at",
            "assembly.mass_properties",
            "measurement.list",
            "inspect.section.curves",
        ] {
            assert_eq!(placed(&copy_session_for_read(&s, read, &json!({}))), placed(&s), "{read}");
        }
    }

    /// An agent's measure of a cut face runs on a copy, alone and in a dry run's batch, and the
    /// copy cuts where the window does: a 40 x 30 x 20 mm box cut at Y 15 has one of 40 x 20 mm,
    /// also while a drag shows the box 50 mm further on.
    #[test]
    fn a_cut_face_is_measured_on_a_copy() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("component.create", json!({"name": "Slider"})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"})).unwrap();
        h.app.run("inspect.section", json!({"plane": "XZ", "at": 15})).unwrap();
        h.app.session.settle_feature_checks(true);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let plane = h.app.session.section[0].id;
        let measure = |x: f64| {
            let face = json!({"type": "cut_face", "body": "Block", "plane": plane, "point": [x, 15, 10]});
            json!({"command": "inspect.measure", "params": {"items": [face]}})
        };
        let dry = json!({"commands": [measure(10.0)], "rollback": true, "discard": true});
        for (method, params, dragged) in
            [("engine.execute", measure(10.0), false), ("engine.batch", dry, false), ("engine.execute", measure(80.0), true)]
        {
            if dragged {
                let part = &h.app.session.doc.occurrences[0];
                let mut pose = part.transform;
                pose[3][0] += 50.0;
                let moves = [(part.id, pose)].into();
                h.app.session.drag_preview = Some(solidcraft_engine::DragPreview { design: h.app.session.doc.clone(), moves });
            }
            let (req, reply) = ControlRequest::new(method, params);
            assert!(req.ticket.take());
            assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "{method}: answered on a copy");
            if let Some(job) = h.app.control_answering.last_mut() {
                let answer = job.done.recv().expect("the copy answers");
                let (tx, done) = std::sync::mpsc::channel();
                tx.send(answer).unwrap();
                job.done = done;
                h.app.poll_control_jobs(&h.ctx);
            }
            let got = reply.try_recv().expect("answered once the copy is done");
            let result = if method == "engine.batch" { &got["result"]["results"][0] } else { &got["result"] };
            let area = result["items"][0]["area_mm2"].as_f64().unwrap_or(f64::NAN);
            assert!((area - 800.0).abs() < 1e-6, "{method}: {got}");
        }
    }

    /// A dry run's batch that drives a joint and then sweeps a clearance, timed: sent with
    /// `discard: true` it runs whole on a copy, beside the window, and the window's design is not
    /// touched (no checkpoint, no drive, no restore). Its reply is that of the same batch run on
    /// the window thread, plus `discarded: true`. Without `discard` it runs on the window thread.
    #[test]
    fn a_dry_run_batch_is_answered_whole_on_a_copy() {
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let request = |arm: u64| {
            json!({"commands": [
                step("joint.drive", json!({"joint": arm, "value": 30})),
                step("inspect.sweep_clearance", json!({"occurrence": "Arm:1", "joint": arm, "from": 0, "to": 90, "step": 30})),
            ], "rollback": true, "timings": true})
        };
        let (mut h, arm, _) = crate::control::tests::joint_drive_design();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let (here, _) = offload(&mut h, &request(arm));
        assert!(here.is_some(), "without `discard` it runs on the window thread");
        let mut dry = request(arm);
        dry["discard"] = json!(true);
        let s = &h.app.session;
        let (doc, revision, generation, undo) = (s.doc.clone(), s.revision, s.doc_revision(), s.undo.len());
        let (left, reply) = offload(&mut h, &dry);
        assert!(left.is_none(), "answered beside the window");
        assert!(h.app.control_job.is_none(), "nothing computed ahead for the window");
        let job = h.app.control_answering.last_mut().expect("answered on a copy");
        let answer = job.done.recv().expect("the copy answers");
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(answer).unwrap();
        job.done = done;
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once the copy is done");
        assert_eq!(beside["ok"], true, "{beside}");
        assert_eq!(beside["result"]["discarded"], true, "{beside}");
        assert_eq!(beside["result"]["completed"], 2, "{beside}");
        assert!(beside["result"]["results"][1]["pairs"].is_array(), "the sweep's result: {beside}");
        assert_eq!(beside["result"]["timings"].as_array().map(Vec::len), Some(2), "{beside}");
        let s = &h.app.session;
        assert!(Arc::ptr_eq(&doc, &s.doc), "the window's design is the one it was");
        assert_eq!((s.revision, s.doc_revision(), s.undo.len()), (revision, generation, undo), "nothing ran on the window");

        // The same batch run on the window thread of a twin replies the same.
        let (mut twin, twin_arm, _) = crate::control::tests::joint_drive_design();
        twin.app.home.open = false;
        twin.app.apply_off_thread = None;
        assert!(*doc == *twin.app.session.doc, "the design the batch was sent for");
        let (req, at_once) = offload(&mut twin, &request(twin_arm));
        twin.app.run_control(&twin.ctx, req.expect("runs at once"));
        let window = at_once.try_recv().expect("answered at once");
        let mut copied = untimed(&beside);
        copied["result"].as_object_mut().unwrap().remove("discarded");
        assert_eq!(copied, untimed(&window));
    }

    /// A dry run's batch sent to a design in a background tab is answered from a copy: that design
    /// is never changed, restored or evaluated again, and the reply is the one of the batch run
    /// there. One with an undo step runs there.
    #[test]
    fn a_dry_run_batch_behind_another_tab_is_answered_on_a_copy() {
        let plate = json!({"length": 40, "width": 30, "height": 10, "operation": "new_body", "body_name": "Plate"});
        let cut = json!({"radius": 3, "height": 10, "base": [10, 10, 0], "operation": "cut", "target": "Plate"});
        // `request` sent to a plate behind another tab: the app, the plate's tab and the reply.
        let send = |request: Value, beside: bool| {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.apply_off_thread = beside.then_some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            h.app.run("solid.box", plate.clone()).unwrap();
            let tab = h.app.docs.current_tab();
            crate::documents::new_tab(&mut h.app);
            let session = &h.app.docs.slot_for_tab(tab).unwrap().session;
            let before = (session.doc.clone(), session.revision, session.undo.len(), session.model.recomputed);
            let (req, reply) = ControlRequest::new("engine.batch", request);
            h.app.docs.slot_for_tab_mut(tab).unwrap().jobs.chat_jobs.held.push_back(req);
            h.app.drain_background_chat_jobs(&h.ctx);
            (h, tab, before, reply)
        };
        let steps = |last: Value| json!([{"command": "solid.cylinder", "params": cut}, last]);
        let measure = json!({"command": "inspect.measure", "params": {"bodies": ["Plate"]}});
        let missing = json!({"command": "solid.fillet", "params": {"edges": ["no-such-edge"], "radius": 1}});
        for (last, completed) in [(measure, 2), (missing, 1)] {
            let commands = steps(last);
            let (mut h, tab, before, reply) = send(json!({"commands": commands, "rollback": true, "discard": true}), true);
            let jobs = &mut h.app.docs.slot_for_tab_mut(tab).unwrap().jobs.chat_jobs;
            assert!(jobs.job.is_none(), "nothing computed ahead for the tab");
            let job = jobs.answering.last_mut().expect("answered on a copy");
            let answer = job.done.recv().expect("the copy answers");
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(answer).unwrap();
            job.done = done;
            h.app.poll_control_jobs(&h.ctx);
            let mut got = reply.try_recv().expect("answered once the copy is done");
            assert_eq!(got["result"]["completed"], completed, "{got}");
            assert_eq!(got["result"].as_object_mut().unwrap().remove("discarded"), Some(json!(true)));
            let session = &h.app.docs.slot_for_tab(tab).unwrap().session;
            assert!(Arc::ptr_eq(&before.0, &session.doc), "the tab's design is the one it was");
            assert_eq!((session.revision, session.undo.len(), session.model.recomputed), (before.1, before.2, before.3), "nothing ran on it");
            let (_twin, _, _, here) = send(json!({"commands": commands, "rollback": true}), false);
            assert_eq!(untimed(&got), untimed(&here.try_recv().expect("answered at once")));
        }
        let undo = json!({"commands": steps(json!({"command": "edit.undo", "params": {}})), "rollback": true, "discard": true});
        let (h, tab, ..) = send(undo, true);
        assert!(h.app.docs.slot_for_tab(tab).unwrap().jobs.chat_jobs.answering.is_empty(), "a copy has no history");
    }

    /// A dry run's batch with a step that only the window answers as it should (the view, the
    /// history, the views of the tab, the design's links) runs on the window thread, as before,
    /// with `discard` or not.
    /// One whose extra step is a reading runs on a copy.
    #[test]
    fn a_dry_run_batch_with_a_window_step_runs_here() {
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let (mut h, arm, _) = crate::control::tests::joint_drive_design();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let drive = step("joint.drive", json!({"joint": arm, "value": 30}));
        let sweep = step("inspect.sweep_clearance", json!({"occurrence": "Arm:1", "joint": arm, "from": 0, "to": 90, "step": 30}));
        let dry = |middle: Value| json!({"commands": [drive.clone(), middle, sweep.clone()], "timings": true, "discard": true});
        let doc = h.app.session.doc.clone();
        let window_steps = ["view.fit", "edit.undo", "tab.view.list", "component.update_links"];
        for middle in window_steps.map(|command| step(command, json!({}))) {
            let (left, _reply) = offload(&mut h, &dry(middle.clone()));
            assert!(left.is_some(), "runs on the window thread: {middle}");
            assert!(h.app.control_answering.is_empty(), "{middle}");
        }
        let mut kept = dry(step("inspect.clearance", json!({})));
        kept["discard"] = json!(false);
        let (left, _reply) = offload(&mut h, &kept);
        assert!(left.is_some(), "without `discard` it runs on the window thread");
        let (left, _reply) = offload(&mut h, &dry(step("inspect.clearance", json!({}))));
        assert!(left.is_none(), "a reading runs on the copy with the rest");
        assert_eq!(h.app.control_answering.len(), 1);
        assert!(Arc::ptr_eq(&doc, &h.app.session.doc), "nothing ran on the window");
    }

    /// A dry run's batch with consecutive `timeline.edit` steps stays on the window path so it
    /// defers refreshes like the window and answers `completed: 2` without `failed` when an
    /// intermediate edit (`height: "0"`) is repaired by the next (`height: "20"`).
    #[test]
    fn a_dry_run_batch_of_edits_stays_on_the_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let box_id = h.app.session.doc.features[0].id;
        let doc = h.app.session.doc.clone();
        let request = |id: u64| {
            json!({
                "commands": [
                    {"command": "timeline.edit", "params": {"feature": id, "set": {"height": "0"}}},
                    {"command": "timeline.edit", "params": {"feature": id, "set": {"height": "20"}}},
                ],
                "rollback": true,
                "timings": true,
            })
        };
        let mut dry = request(box_id);
        dry["discard"] = json!(true);
        let (left, reply) = offload(&mut h, &dry);
        let req = left.expect("consecutive timeline.edit steps stay on the window thread");
        assert!(h.app.control_answering.is_empty(), "not run on a copy");
        h.app.run_control(&h.ctx, req);
        let here = reply.try_recv().expect("answered on the window thread");
        assert_eq!(here["ok"], true, "{here}");
        assert_eq!(here["result"]["completed"], 2, "{here}");
        assert!(here["result"].get("failed").is_none(), "{here}");
        assert!(here["result"].get("discarded").is_none(), "{here}");

        // The same batch on a twin's window thread replies the same.
        let mut twin = crate::scenario::Harness::new();
        twin.app.home.open = false;
        twin.app.apply_off_thread = None;
        twin.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let twin_id = twin.app.session.doc.features[0].id;
        assert_eq!(twin_id, box_id);
        assert!(*doc == *twin.app.session.doc, "the design the batch was sent for");
        let (req_twin, reply_twin) = offload(&mut twin, &request(twin_id));
        twin.app.run_control(&twin.ctx, req_twin.expect("runs at once"));
        let window = reply_twin.try_recv().expect("answered at once");
        assert_eq!(untimed(&here), untimed(&window));
    }

    #[test]
    fn model_edges_and_model_faces_are_read_on_a_copy() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = false;
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let here_edges = h.app.run("model.edges", json!({"body": "Body1"})).unwrap();
        let here_faces = h.app.run("model.faces", json!({"body": "Body1"})).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (req_edges, reply_edges) = ControlRequest::new("engine.execute", json!({"command": "model.edges", "params": {"body": "Body1"}}));
        let (req_faces, reply_faces) = ControlRequest::new("engine.execute", json!({"command": "model.faces", "params": {"body": "Body1"}}));
        assert!(copy_read_for(&h.app.session, &req_edges).is_some());
        assert!(copy_read_for(&h.app.session, &req_faces).is_some());
        tx.send(req_edges).unwrap();
        tx.send(req_faces).unwrap();
        h.frames(1);
        assert_eq!(h.app.control_answering.len(), 2, "both read a copy off the window thread");
        let mut got_edges = None;
        let mut got_faces = None;
        for _ in 0..100 {
            if got_edges.is_none() {
                got_edges = reply_edges.try_recv().ok();
            }
            if got_faces.is_none() {
                got_faces = reply_faces.try_recv().ok();
            }
            if got_edges.is_some() && got_faces.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        assert_eq!(got_edges.expect("edges reply")["result"], here_edges);
        assert_eq!(got_faces.expect("faces reply")["result"], here_faces);
    }

    #[test]
    fn copy_reads_wait_in_held_when_answering_slots_are_full() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run("solid.sphere", json!({"diameter": 4})).unwrap();
        let mut holders = Vec::new();
        for _ in 0..MAX_ANSWERING {
            let (dummy_req, _dummy_reply) = ControlRequest::new("engine.execute", json!({"command": "inspect.measure", "params": {}}));
            let (worker, done) = std::sync::mpsc::channel();
            holders.push(worker);
            h.app.control_answering.push(ControlJob {
                label: String::new(),
                req: dummy_req,
                work: Work::Answer { inspection: None, writes_file: false, file_copy_uid: None },
                done,
                started: 0.0,
                steps: None,
            });
        }
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "model.faces", "params": {"body": "Body1"}}));
        tx.send(req).unwrap();
        h.frames(3);
        assert_eq!(h.app.control_answering.len(), MAX_ANSWERING);
        assert_eq!(h.app.control_held.len(), 1, "5th copy-read waits in held instead of running on window thread");
        assert!(matches!(reply.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));

        // Opening a file picker while answering slots are full still keeps the saturated read held.
        h.app.services.pick_open = Some(Box::new(|_| Box::pin(std::future::pending())));
        h.app.pick_open(|_, _| {});
        assert!(h.app.file_picker_busy());
        h.frames(2);
        assert_eq!(h.app.control_held.len(), 1, "saturated copy-read stays held even while a file picker is open");
        assert!(matches!(reply.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
        h.app.file_picker = None;

        let _ = holders.remove(0).send(Some(json!({"ok": true, "result": {}})));
        let mut got = None;
        for _ in 0..100 {
            if let Ok(r) = reply.try_recv() {
                got = Some(r);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        let got = got.expect("held copy-read dispatches once a slot clears");
        assert_eq!(got["ok"], true, "{got}");
        assert!(h.app.control_held.is_empty());
        for w in holders {
            let _ = w.send(Some(json!({"ok": true, "result": {}})));
        }
        h.frames(1);
    }

    #[test]
    fn held_copy_reads_keep_their_document_across_tab_switches() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"})).unwrap();
        let doc_a = h.app.session.document_id.clone();

        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.sphere", json!({"diameter": 6})).unwrap();
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, doc_a);

        let mut holders = Vec::new();
        for _ in 0..MAX_ANSWERING {
            let (dummy_req, _dummy_reply) = ControlRequest::new("engine.execute", json!({"command": "inspect.measure", "params": {}}));
            let (worker, done) = std::sync::mpsc::channel();
            holders.push(worker);
            h.app.control_answering.push(ControlJob {
                label: String::new(),
                req: dummy_req,
                work: Work::Answer { inspection: None, writes_file: false, file_copy_uid: None },
                done,
                started: 0.0,
                steps: None,
            });
        }
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (req, reply) = ControlRequest::new("engine.execute", json!({"document": doc_a, "command": "model.faces", "params": {"body": "Body1"}}));
        tx.send(req).unwrap();
        h.frames(2);
        assert_eq!(h.app.control_held.len(), 1);

        // Switch to Tab B (1-face sphere) before an answering slot frees; held request must still read Tab A (6-face box).
        crate::documents::switch(&mut h.app, 1);
        assert_ne!(h.app.session.document_id, doc_a);
        let _ = holders.remove(0).send(Some(json!({"ok": true, "result": {}})));
        let mut got = None;
        for _ in 0..100 {
            if let Ok(r) = reply.try_recv() {
                got = Some(r);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        let got = got.expect("held copy-read resolves after tab switch");
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(got["result"]["faces"].as_array().map(Vec::len), Some(6), "must read Tab A's box faces, not Tab B's sphere: {got}");
        for w in holders {
            let _ = w.send(Some(json!({"ok": true, "result": {}})));
        }
        h.frames(1);
    }

    #[test]
    fn model_edges_and_model_faces_copy_reads_reflect_drag_preview() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.run("component.create", json!({"name": "Slider"})).unwrap();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"})).unwrap();
        let occ = h.app.session.doc.occurrences[0].clone();
        let mut moved = occ.transform;
        moved[3][0] += 25.0;
        h.app.session.drag_preview = Some(solidcraft_engine::DragPreview {
            design: std::sync::Arc::clone(&h.app.session.doc),
            moves: [(occ.id, moved)].into_iter().collect(),
        });
        let expected_edges = h.app.run("model.edges", json!({"body": "Body1"})).unwrap();
        let expected_faces = h.app.run("model.faces", json!({"body": "Body1"})).unwrap();
        assert!(expected_faces["faces"][0]["centroid"][0].as_f64().unwrap() >= 25.0, "preview shift applied: {expected_faces}");

        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (req_edges, reply_edges) = ControlRequest::new("engine.execute", json!({"command": "model.edges", "params": {"body": "Body1"}}));
        let (req_faces, reply_faces) = ControlRequest::new("engine.execute", json!({"command": "model.faces", "params": {"body": "Body1"}}));
        tx.send(req_edges).unwrap();
        tx.send(req_faces).unwrap();
        h.frames(1);
        let mut got_edges = None;
        let mut got_faces = None;
        for _ in 0..100 {
            if got_edges.is_none() {
                got_edges = reply_edges.try_recv().ok();
            }
            if got_faces.is_none() {
                got_faces = reply_faces.try_recv().ok();
            }
            if got_edges.is_some() && got_faces.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.frames(1);
        }
        assert_eq!(got_edges.expect("edges")["result"], expected_edges);
        assert_eq!(got_faces.expect("faces")["result"], expected_faces);
    }

    /// The desktop app (`apply_off_thread` set) with a box the user made, its checks ended. Each
    /// test then holds a check of it running beside the window (`timeline::tick_feature_checks`)
    /// with `running_feature_checks_for_tests`, which ends when the test says so.
    fn desktop_window_with_a_box() -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        // An agent's design change runs here, as it did before it computed on a copy.
        h.app.preferences.agent_off_thread = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.app.session.settle_feature_checks(true);
        h.frames(1);
        h
    }

    /// Frames until `reply` comes (the frame that settles the ended check answers).
    fn frames_until(h: &mut crate::scenario::Harness, reply: &std::sync::mpsc::Receiver<Value>) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            h.frames(1);
            if let Ok(v) = reply.try_recv() {
                return v;
            }
            assert!(std::time::Instant::now() < deadline, "no answer once the check ended");
            std::thread::yield_now();
        }
    }

    /// #29136: an agent's read that comes while the user's last edit is still being checked
    /// waits for the check held, not on the window thread: the frames that take it return with
    /// the check still running and nothing answered. Once the check ends, the frame that settles
    /// it answers the read as `control::handle` answers it with every feature checked.
    #[test]
    fn an_agent_read_waits_held_for_running_feature_checks() {
        let mut h = desktop_window_with_a_box();
        let end = h.app.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (read, reply) = ControlRequest::new("document.selection", json!({}));
        tx.send(read).unwrap();
        h.frames(2);
        assert!(h.app.session.model.checking_features(), "no frame waited for the check");
        assert_eq!(h.app.control_held.len(), 1, "the read waits held");
        assert!(reply.try_recv().is_err(), "not answered before the check ends");
        end();
        let got = frames_until(&mut h, &reply);
        assert!(!h.app.session.model.checking_features());
        assert!(h.app.control_held.is_empty());
        // What the read got is what it gets on the window thread, every feature checked.
        let (read, _reply) = ControlRequest::new("document.selection", json!({}));
        let crate::control::Outcome::Done(direct) = crate::control::handle(&mut h.app, &h.ctx, &read) else {
            panic!("a selection is answered at once")
        };
        assert_eq!(got, direct);
        assert_eq!(got["ok"], true, "{got}");
    }

    /// A request for a background tab held for its design's checks keeps waiting when a read
    /// answered on a copy comes meanwhile: the window waits for those checks once per hold, not
    /// again after each such read.
    #[test]
    fn a_read_on_a_copy_leaves_a_background_request_waiting_for_the_checks() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.settle_feature_checks(true);
        let end = s.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let on = Some(std::time::Duration::ZERO);
        let (revision, _revision_reply) = ControlRequest::new("engine.execute", json!({"command": "document.revision", "params": {}}));
        let (edges, _edges_reply) = ControlRequest::new("engine.execute", json!({"command": "model.edges", "params": {"body": "Body1"}}));
        assert!(copy_read_for(&s, &edges).is_some() && copy_read_for(&s, &revision).is_none());
        let mut waiting = false;
        assert!(background_checks_hold(&mut s, &mut waiting, 0, &revision, on, false), "the request waits held");
        assert!(waiting);
        assert!(!background_checks_hold(&mut s, &mut waiting, 0, &edges, on, false), "a read on a copy does not wait");
        assert!(waiting, "the held request still waits for the checks");
        assert!(background_checks_hold(&mut s, &mut waiting, 0, &revision, on, false));
        end();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while background_checks_hold(&mut s, &mut waiting, 0, &revision, on, false) {
            assert!(std::time::Instant::now() < deadline, "the checks never ended");
            std::thread::yield_now();
        }
        assert!(!waiting && !s.model.checking_features());
    }

    /// A plugin's command called by its own id (`acme.gear`) is a plugin run, answered beside the
    /// window: on a background tab whose checks run it does not wait for them, as `plugin.run`
    /// does not, though the queue makes it a `plugin.run` only once it takes it.
    #[test]
    fn a_plugin_command_by_its_own_id_does_not_wait_for_a_background_designs_checks() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        s.settle_feature_checks(true);
        s.plugin_state.packages.insert("acme".into(), "plugins/acme".into());
        let end = s.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let on = Some(std::time::Duration::ZERO);
        let (gear, _gear_reply) = ControlRequest::new("engine.execute", json!({"command": "acme.gear", "params": {"approval": "a"}}));
        let mut normalized = gear.params.clone();
        crate::plugins::normalize_request(&s, &gear.method, &mut normalized).unwrap();
        assert_eq!(normalized["command"], "plugin.run", "{normalized}");
        let mut waiting = false;
        if cfg!(not(target_arch = "wasm32")) {
            assert!(!background_checks_hold(&mut s, &mut waiting, 0, &gear, on, false), "the plugin's command does not wait");
            assert!(!waiting);
        }
        let (other, _other_reply) = ControlRequest::new("engine.execute", json!({"command": "other.gear", "params": {"approval": "a"}}));
        assert!(background_checks_hold(&mut s, &mut waiting, 0, &other, on, false), "a command of no installed plugin waits");
        end();
        s.settle_feature_checks(true);
    }

    /// #29136: requests that come while a check runs run in the order they came once it ends:
    /// a read sent after a design change reads the design changed, as when the window waited
    /// for the check, though a read can otherwise answer while a design change waits.
    #[test]
    fn requests_held_for_running_feature_checks_keep_their_order() {
        let mut h = desktop_window_with_a_box();
        let end = h.app.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (change, change_reply) = ControlRequest::new(
            "engine.execute",
            json!({"command": "solid.box", "params": {"corner": [20, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}}),
        );
        let (read, read_reply) = ControlRequest::new("document.revision", json!({}));
        tx.send(change).unwrap();
        tx.send(read).unwrap();
        h.frames(2);
        assert!(h.app.session.model.checking_features(), "no frame waited for the check");
        assert!(change_reply.try_recv().is_err() && read_reply.try_recv().is_err(), "nothing answered before the check ends");
        assert_eq!(h.app.session.model.state().bodies.len(), 1, "the design is as the user left it");
        end();
        let read_got = frames_until(&mut h, &read_reply);
        let change_got = change_reply.try_recv().expect("the design change was answered first");
        assert_eq!(change_got["ok"], true, "{change_got}");
        assert_eq!(h.app.session.model.state().bodies.len(), 2);
        let (read, _reply) = ControlRequest::new("document.revision", json!({}));
        let crate::control::Outcome::Done(direct) = crate::control::handle(&mut h.app, &h.ctx, &read) else {
            panic!("a revision is answered at once")
        };
        assert_eq!(read_got, direct, "the read came after the change and read it");
    }

    /// While a request waits held for the checks of the user's last edit, requests that do not
    /// read the design being checked are still taken off the control channel and answered: a read
    /// of the design in another tab, and `document.list`. A newer request on the active design
    /// still waits behind the held one, and both run once the checks end.
    #[test]
    fn requests_for_other_designs_answer_while_one_waits_for_the_checks() {
        let mut h = desktop_window_with_a_box();
        let doc_a = h.app.session.document_id.clone();
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4})).unwrap();
        h.app.session.settle_feature_checks(true);
        let doc_b = h.app.session.document_id.clone();
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, doc_a);
        h.frames(1);
        let end = h.app.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (held, held_reply) = ControlRequest::new("document.revision", json!({}));
        let (other_tab, other_reply) =
            ControlRequest::new("engine.execute", json!({"document": doc_b, "command": "model.faces", "params": {"body": "Body1"}}));
        let (list, list_reply) = ControlRequest::new("engine.execute", json!({"command": "document.list", "params": {}}));
        let (behind, behind_reply) = ControlRequest::new("document.selection", json!({}));
        for req in [held, other_tab, list, behind] {
            tx.send(req).unwrap();
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let (mut other_got, mut list_got) = (None, None);
        while other_got.is_none() || list_got.is_none() {
            h.frames(1);
            other_got = other_got.or_else(|| other_reply.try_recv().ok());
            list_got = list_got.or_else(|| list_reply.try_recv().ok());
            assert!(
                std::time::Instant::now() < deadline,
                "the other tab's read and document.list wait for the active design's checks (answered: {}, {})",
                other_got.is_some(),
                list_got.is_some()
            );
            std::thread::yield_now();
        }
        assert!(h.app.session.model.checking_features(), "answered while the check runs");
        let other_got = other_got.unwrap_or_default();
        assert_eq!(other_got["ok"], true, "{other_got}");
        assert_eq!(other_got["result"]["faces"].as_array().map(Vec::len), Some(6), "{other_got}");
        let list_got = list_got.unwrap_or_default();
        assert_eq!(list_got["ok"], true, "{list_got}");
        assert_eq!(list_got["result"]["documents"].as_array().map(Vec::len), Some(2), "{list_got}");
        assert_eq!(list_got["result"]["active_document_id"], json!(doc_a), "{list_got}");
        // The requests on the active design still wait for the check, in the order they came.
        assert!(held_reply.try_recv().is_err() && behind_reply.try_recv().is_err(), "the active design's requests wait for the check");
        assert_eq!(h.app.control_held.len(), 2, "the newer request waits held behind the first");
        end();
        let held_got = frames_until(&mut h, &held_reply);
        let behind_got = frames_until(&mut h, &behind_reply);
        assert!(!h.app.session.model.checking_features());
        assert!(h.app.control_held.is_empty());
        assert_eq!(held_got["ok"], true, "{held_got}");
        assert_eq!(behind_got["ok"], true, "{behind_got}");
    }

    #[test]
    fn background_close_with_then_activate_waits_behind_held_active_edits_while_plain_close_answers() {
        let mut h = desktop_window_with_a_box();
        let doc_a = h.app.session.document_id.clone();
        let docs_a_before = h.app.session.doc.features.len();
        crate::documents::new_tab(&mut h.app);
        let doc_b = h.app.session.document_id.clone();
        crate::documents::new_tab(&mut h.app);
        let doc_c = h.app.session.document_id.clone();
        let docs_c_before = h.app.session.doc.features.len();
        crate::documents::new_tab(&mut h.app);
        let doc_d = h.app.session.document_id.clone();
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, doc_a);
        h.frames(1);

        let end = h.app.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);

        let (held_read, held_read_reply) = ControlRequest::new("document.revision", json!({}));
        let (held_box, held_box_reply) =
            ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {"length": 3, "width": 3, "height": 3}}));
        let (close_activate, close_activate_reply) = ControlRequest::new(
            "engine.execute",
            json!({"document": doc_b, "command": "document.close", "params": {"document_id": doc_b, "then_activate": doc_c}}),
        );
        for req in [held_read, held_box, close_activate] {
            tx.send(req).unwrap();
        }
        h.frames(1);

        assert_eq!(h.app.session.document_id, doc_a, "close with then_activate must not switch active tab while held requests wait");
        assert!(h.app.session.model.checking_features(), "check still runs");
        assert_eq!(h.app.docs.count(), 4, "tab B must remain open behind held requests");
        assert!(held_read_reply.try_recv().is_err());
        assert!(held_box_reply.try_recv().is_err());
        assert!(close_activate_reply.try_recv().is_err());

        // Plain background close without `then_activate` still answers right away during checks.
        let (plain_close, plain_close_reply) = ControlRequest::new("document.close", json!({"document": doc_d}));
        tx.send(plain_close).unwrap();
        let plain_got = frames_until(&mut h, &plain_close_reply);
        assert_eq!(plain_got["ok"], true, "{plain_got}");
        assert!(h.app.session.model.checking_features(), "check still runs after plain background close");
        assert_eq!(h.app.session.document_id, doc_a);
        assert_eq!(h.app.docs.count(), 3);

        end();
        let held_got = frames_until(&mut h, &held_read_reply);
        let box_got = frames_until(&mut h, &held_box_reply);
        let close_got = frames_until(&mut h, &close_activate_reply);
        assert_eq!(held_got["ok"], true, "{held_got}");
        assert_eq!(box_got["ok"], true, "{box_got}");
        assert_eq!(close_got["ok"], true, "{close_got}");
        assert_eq!(h.app.session.document_id, doc_c, "C becomes active after A's edits finish");
        assert_eq!(h.app.session.doc.features.len(), docs_c_before, "C must remain untouched");
        assert_eq!(h.app.docs.count(), 2, "B closed cleanly");
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, doc_a);
        assert_eq!(h.app.session.doc.features.len(), docs_a_before + 1, "box landed in A, not C");
    }

    #[test]
    fn control_checks_barrier_stays_up_when_held_loop_hits_frame_budget() {
        let mut h = desktop_window_with_a_box();
        let before = h.app.session.design_revision();
        let end = h.app.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);

        let mut read_replies = Vec::with_capacity(70);
        for _ in 0..70 {
            let (req, rep) = ControlRequest::new("document.revision", json!({}));
            tx.send(req).unwrap();
            read_replies.push(rep);
        }
        let (edit_req, edit_reply) =
            ControlRequest::new("engine.execute", json!({"command": "solid.box", "params": {"length": 4, "width": 4, "height": 4}}));
        tx.send(edit_req).unwrap();

        // Drain all 71 requests into `control_held` over 2 frames (`PER_FRAME = 64`) while checks hold.
        h.frames(2);
        assert_eq!(h.app.control_held.len(), 71, "all 71 requests queued in control_held");
        assert!(h.app.control_checks_waiting);

        // End the checks, then stop on the first frame that runs held requests: the frames before
        // it only settle the checks. It runs 64 reads; 6 reads + solid.box remain held.
        end();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.control_held.len() == 71 {
            assert!(std::time::Instant::now() < deadline, "the held requests run once the check ended");
            h.frames(1);
        }
        assert_eq!(h.app.control_held.len(), 7, "budget of 64 left remaining requests held");
        assert!(edit_reply.try_recv().is_err(), "box still waits in control_held");

        // Send a newer read while `solid.box` is still waiting in `control_held`.
        let (late_read, late_reply) = ControlRequest::new("document.revision", json!({}));
        tx.send(late_read).unwrap();
        let late_got = frames_until(&mut h, &late_reply);
        let edit_got = frames_until(&mut h, &edit_reply);
        assert_eq!(edit_got["ok"], true, "{edit_got}");
        assert_eq!(late_got["ok"], true, "{late_got}");
        // What `document.revision` answers now: the read answered with it, so it ran after the edit.
        let after = h.app.session.design_revision();
        assert_ne!(after, before, "the edit changed the design");
        assert_eq!(
            late_got["result"]["revision"], after,
            "late read must observe the edit ahead of it (before={before}, after={after}, got={late_got})"
        );
    }

    /// #29136 measure (`--include-ignored`): how long the window is held by an agent's read
    /// (`document.selection`, sent after every MCP tool reply) that comes while SMLib checks the
    /// user's last edit, a pattern of `n` x `n` holes through a plate. Both sides take the same
    /// steps: the edit from the window, one frame drawn (its check goes on beside it), then the
    /// read. Before: the frame that takes the read runs `control::handle`, which waits for the
    /// check on the window thread (the call main's frame makes, unchanged here). Now: the read is
    /// sent on the control channel; the longest frame until it is answered, and that time. A
    /// third design measures what is left of the check at that point (`settle_feature_checks`).
    /// One untimed design of each size first, then two rounds, the sides in alternate order.
    #[test]
    #[ignore = "measure: run with --include-ignored"]
    fn measure_window_held_by_an_agent_read_during_feature_checks() {
        const SIZES: [u32; 2] = [40, 60];
        fn ms(d: std::time::Duration) -> f64 {
            d.as_secs_f64() * 1000.0
        }
        /// The plate edited from the window and one frame drawn after the edit; that frame's time.
        fn edited_plate(n: u32) -> (crate::scenario::Harness, std::time::Duration) {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.apply_off_thread = Some(crate::dialogs::APPLY_AT_ONCE);
            let size = 10.0 * f64::from(n) + 10.0;
            h.app.run("solid.box", json!({"body_name": "Plate", "length": size, "width": size, "height": 5})).unwrap();
            h.app.run("solid.cylinder", json!({"radius": 2, "height": 20, "base": [10, 10, -5], "operation": "cut", "name": "Hole"})).unwrap();
            h.app.session.settle_feature_checks(true);
            h.frames(1);
            // The user's edit, from the window: its check goes on beside it.
            h.app
                .run(
                    "solid.pattern.rectangular",
                    json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": n, "spacing1": 10, "dir2": [0, 1, 0], "count2": n, "spacing2": 10}),
                )
                .unwrap();
            let started = std::time::Instant::now();
            h.frames(1);
            (h, started.elapsed())
        }
        fn before(round: u32, n: u32) {
            let (mut h, idle) = edited_plate(n);
            let running = h.app.session.model.checking_features();
            let (read, _reply) = ControlRequest::new("document.selection", json!({}));
            let started = std::time::Instant::now();
            let _ = crate::control::handle(&mut h.app, &h.ctx, &read);
            let held = started.elapsed();
            println!(
                "I42_MEASURE round={round} holes={} side=before checks_running={running} idle_frame_ms={:.1} window_held_ms={:.1} answered_ms={:.1}",
                n * n,
                ms(idle),
                ms(held),
                ms(held)
            );
        }
        fn now(round: u32, n: u32) {
            let (mut h, idle) = edited_plate(n);
            let running = h.app.session.model.checking_features();
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.control_rx = Some(rx);
            let (read, reply) = ControlRequest::new("document.selection", json!({}));
            let sent = std::time::Instant::now();
            tx.send(read).unwrap();
            let mut longest = std::time::Duration::ZERO;
            let mut frames = 0_u32;
            let answer = loop {
                let frame = std::time::Instant::now();
                h.frames(1);
                longest = longest.max(frame.elapsed());
                frames += 1;
                if let Ok(v) = reply.try_recv() {
                    break v;
                }
                std::thread::yield_now();
            };
            let answered = sent.elapsed();
            assert_eq!(answer["ok"], true, "{answer}");
            println!(
                "I42_MEASURE round={round} holes={} side=now checks_running={running} idle_frame_ms={:.1} window_held_ms={:.1} answered_ms={:.1} frames={frames}",
                n * n,
                ms(idle),
                ms(longest),
                ms(answered)
            );
        }
        for n in SIZES {
            let (mut h, _) = edited_plate(n);
            h.app.session.settle_feature_checks(true);
        }
        for round in 1..=2 {
            for n in SIZES {
                let (mut h, idle) = edited_plate(n);
                let running = h.app.session.model.checking_features();
                let started = std::time::Instant::now();
                h.app.session.settle_feature_checks(true);
                let left = started.elapsed();
                println!(
                    "I42_CHECK round={round} holes={} checks_running={running} idle_frame_ms={:.1} check_left_after_the_frame_ms={:.1}",
                    n * n,
                    ms(idle),
                    ms(left)
                );
                drop(h);
                if round == 1 {
                    before(round, n);
                    now(round, n);
                } else {
                    now(round, n);
                    before(round, n);
                }
            }
        }
    }

    /// #39688: the copy leaves a run of sketch moves to its last one only where the window does:
    /// not for a script, a batch without `rollback`, a background tab, or moves with a step between
    /// them that the copy passes over.
    #[test]
    fn a_copy_evaluates_sketch_moves_together_only_as_the_window_does() {
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let moves = |x: i32| step("sketch.move_points", json!({"sketch": "Base", "moves": [{"near": [x, 0], "to": [x + 1, 0]}]}));
        let run = json!({"commands": [moves(0), moves(1), step("view.front", json!({}))]});
        assert!(leaves_moves_together("engine.batch", &run, true));
        assert!(!leaves_moves_together("engine.batch", &run, false));
        // Only a run of them leaves designs out.
        assert!(skips_moves("engine.batch", &run, true) && !skips_moves("engine.batch", &run, false));
        assert!(!skips_moves("engine.batch", &json!({"commands": [moves(0), step("view.front", json!({}))]}), true));
        assert!(!leaves_moves_together("engine.script", &run, true));
        let mut kept = run.clone();
        kept["rollback"] = json!(false);
        assert!(!leaves_moves_together("engine.batch", &kept, true));
        let parted = json!({"commands": [moves(0), step("view.front", json!({})), moves(1)]});
        assert!(!leaves_moves_together("engine.batch", &parted, true));
    }

    /// #25448: the steps of a batch that leave the design as it is (a measure, an inspection, a
    /// save or an export to a file, the view, the selection, a checkpoint) no longer end what is
    /// computed ahead: the design changes after them are computed too, and the chip and the
    /// operations panel name each by its place in the batch. A design change that can't be
    /// computed ahead still ends them; a timed batch or one refused before it runs computes none.
    #[test]
    fn a_batch_computes_ahead_past_its_measures_and_saves() {
        let h = crate::scenario::Harness::new();
        let hole = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 10, -1], "axis": [0, 0, 1], "radius": 3, "height": 20, "operation": "cut"}});
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let ids = |method: &str, request: &Value| ahead_commands(method, request).into_iter().map(|(c, _)| c).collect::<Vec<_>>();
        let passed = json!({"commands": [
            step("inspect.measure", json!({})),
            hole(20.0),
            step("file.save_as", json!({"path": "part.solidcraft"})),
            step("document.inspect", json!({})),
            step("view.front", json!({})),
            step("select.clear", json!({})),
            step("edit.checkpoint", json!({})),
            step("file.export", json!({"path": "part.stl"})),
            hole(30.0),
        ]});
        // The measures run ahead too (#29189), so that the window finds the bodies measured.
        let computed = ["inspect.measure", "solid.cylinder", "document.inspect", "solid.cylinder"];
        assert_eq!(ids("engine.batch", &passed), computed);
        assert_eq!(batch_ahead(&passed).into_iter().map(|(i, _)| i).collect::<Vec<_>>(), [0, 1, 3, 8]);
        // A script too, as an object or as its bare array.
        assert_eq!(ids("engine.script", &passed), computed);
        assert_eq!(ids("engine.script", &passed["commands"]), computed);

        // The chip says the step of the batch being computed, of all of them.
        let steps = Steps::new(&h.app, &passed, &ahead_commands("engine.batch", &passed));
        steps.now.store(2, Ordering::Relaxed);
        assert_eq!(steps.counts(), (1, 9));
        assert_eq!(steps.current(), label_for(&h.app.preferences.language, "solid.cylinder"));
        assert_eq!(steps.upcoming().count(), 7, "the save to the second hole");
        steps.now.store(4, Ordering::Relaxed);
        assert_eq!(steps.counts(), (8, 9));
        assert_eq!(steps.upcoming().count(), 0);

        // Parameter edits coalesced into one rebuild are computed ahead as that one edit.
        let width = |w: &str| step("parameters.change", json!({"name": "w", "expression": w}));
        let coalesced = json!({"commands": [step("inspect.measure", json!({})), width("20 mm"), width("30 mm")], "coalesce_parameters": true});
        assert_eq!(ids("engine.batch", &coalesced), ["inspect.measure", "parameters.change"]);

        // An import changes the design and is not computed ahead: it ends them.
        let import =
            json!({"commands": [step("inspect.measure", json!({})), hole(20.0), step("file.import", json!({"path": "in.step"})), hole(30.0)]});
        assert_eq!(ids("engine.batch", &import), ["inspect.measure", "solid.cylinder"]);
        // Timings measure the run on the window thread.
        let mut timed = passed.clone();
        timed["timings"] = json!(true);
        assert!(ids("engine.batch", &timed).is_empty());
        // Refused before any step runs: the refusal comes at once.
        let refused = json!({"commands": [step("inspect.measure", json!({})), hole(20.0), step("doc.open", json!({"path": "x.solidcraft"}))]});
        assert!(ids("engine.batch", &refused).is_empty());
    }

    /// A 200 × 200 × 10 plate with `holes` 4 mm holes through it, in rows from its corner.
    fn plate_with_holes(holes: u32) -> crate::scenario::Harness {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 200, "width": 200, "height": 10})).unwrap();
        for i in 0..holes {
            let (x, y) = (10.0 + 12.0 * f64::from(i % 15), 10.0 + 12.0 * f64::from(i / 15));
            h.app.run("solid.cylinder", json!({"base": [x, y, -1], "axis": [0, 0, 1], "radius": 2, "height": 12, "operation": "cut"})).unwrap();
        }
        h
    }

    /// A batch as an agent sends it: a measure first, then `cuts` holes through the plate (clear of
    /// [`plate_with_holes`]' rows), a measure again, and an export to `export` when given.
    fn measure_first_batch(cuts: u32, export: Option<&std::path::Path>) -> Value {
        let measure = json!({"command": "inspect.measure", "params": {}});
        let mut commands = vec![measure.clone()];
        for i in 0..cuts {
            let (x, y) = (10.0 + 12.0 * f64::from(i % 15), 150.0 + 12.0 * f64::from(i / 15));
            commands.push(json!({"command": "solid.cylinder", "params": {"base": [x, y, -1], "axis": [0, 0, 1], "radius": 3, "height": 12, "operation": "cut"}}));
        }
        commands.push(measure);
        if let Some(path) = export {
            commands.push(json!({"command": "file.export", "params": {"path": path}}));
        }
        json!({"commands": commands})
    }

    /// Wait for the worker of the design change computing (an explicit wait on its channel, not a
    /// sleep), and leave its result for the frame that polls it.
    fn worker_done(app: &mut SolveApp) {
        let job = app.control_job.as_mut().expect("a design change computes");
        let result = job.done.recv().expect("the worker answers");
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        job.done = done;
    }

    /// A reply without its times (`ms`, `*_ms`), which differ from one run to the next, and with
    /// whether the design changed for its `revisions`, whose numbers do too.
    fn untimed(v: &Value) -> Value {
        match v {
            Value::Object(o) if o.contains_key("before") && o.contains_key("after") && o.len() == 2 => json!({"changed": o["after"] != o["before"]}),
            Value::Object(o) => {
                Value::Object(o.iter().filter(|(k, _)| *k != "ms" && !k.ends_with("_ms")).map(|(k, v)| (k.clone(), untimed(v))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(untimed).collect()),
            _ => v.clone(),
        }
    }

    /// `request`, taken by the window as a frame takes it, and offloaded: `None` when it left the
    /// window thread.
    fn offload(h: &mut crate::scenario::Harness, request: &Value) -> (Option<ControlRequest>, Receiver<Value>) {
        let (req, reply) = ControlRequest::new("engine.batch", request.clone());
        assert!(req.ticket.take());
        (h.app.offload_control_into(&h.ctx, req, JobTarget::App), reply)
    }

    /// A second plate with `holes` holes, made as the first was, that runs `request` at once on
    /// the window thread, as it ran before #25448 (with the preference off it still does): the
    /// plate and its reply. It is no undo of the first plate, since a feature made after an undo
    /// takes a new id (#28014).
    fn again_at_once(holes: u32, base: &solidcraft_engine::doc::Document, request: &Value) -> (crate::scenario::Harness, Value) {
        let mut h = plate_with_holes(holes);
        h.app.apply_off_thread = None;
        assert!(*base == *h.app.session.doc, "the design the batch was sent for");
        let (req, reply) = offload(&mut h, request);
        h.app.run_control(&h.ctx, req.expect("runs at once"));
        let reply = reply.try_recv().expect("answered at once");
        (h, reply)
    }

    /// #25448: a batch that measures first, then changes the design, then exports it. The frame it
    /// arrives in only starts the evaluation of its design changes on a worker; once that is in,
    /// the frame that runs it computes no feature again, and the evaluation ahead wrote no file.
    /// The reply, the design, its history and the file written are those of the same batch run at
    /// once on the window thread, as before.
    #[test]
    fn a_batch_that_measures_first_computes_its_design_changes_beside_the_window() {
        let mut h = plate_with_holes(12);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let path = h.dir.join("plate.stl");
        let request = measure_first_batch(6, Some(&path));
        let base = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let (left, reply) = offload(&mut h, &request);
        assert!(left.is_none(), "the batch leaves the window thread");
        let ahead = h.app.control_job.as_ref().and_then(|job| match &job.work {
            Work::Ahead { commands, .. } => Some(commands.len()),
            _ => None,
        });
        assert_eq!(ahead, Some(8), "its measures and its six cuts are computed ahead");
        assert!(Arc::ptr_eq(&base, &h.app.session.doc), "nothing applied while it computes");
        assert!(reply.try_recv().is_err());
        worker_done(&mut h.app);
        assert!(!path.exists(), "the evaluation ahead writes no file");
        let recomputed = h.app.session.model.recomputed;
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once its evaluation is in");
        assert_eq!(beside["ok"], true, "{beside}");
        assert_eq!(beside["result"]["completed"], 9, "{beside}");
        assert_eq!(h.app.session.model.recomputed, recomputed, "the window computed no feature again");
        let (doc, history, file) = (h.app.session.doc.clone(), h.app.session.undo.len(), std::fs::read(&path).unwrap());
        assert!(history > undo);

        std::fs::remove_file(&path).unwrap();
        let (twin, here) = again_at_once(12, &base, &request);
        assert_eq!(untimed(&beside), untimed(&here));
        assert!(*doc == *twin.app.session.doc, "the same design");
        assert_eq!(history, twin.app.session.undo.len(), "the same history");
        assert!(file == std::fs::read(&path).unwrap(), "the same file, to the byte");
    }

    /// #25448: a batch that measures first and fails at a later step answers as it did, with the
    /// failing step and its error, and leaves the design as it did: back where it was with
    /// `rollback`, the steps before the failure kept without.
    #[test]
    fn a_measure_first_batch_that_fails_answers_and_rolls_back_as_before() {
        for rollback in [true, false] {
            let mut h = plate_with_holes(4);
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            let mut request = measure_first_batch(2, None);
            let commands = request["commands"].as_array_mut().unwrap();
            commands.insert(2, json!({"command": "solid.fillet", "params": {"edges": ["no-such-edge"], "radius": 2}}));
            request["rollback"] = json!(rollback);
            let base = h.app.session.doc.clone();
            let (left, reply) = offload(&mut h, &request);
            assert!(left.is_none(), "the batch leaves the window thread");
            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            let beside = reply.try_recv().expect("answered once its evaluation is in");
            assert_eq!(beside["result"]["failed"]["index"], 2, "{beside}");
            assert_eq!(beside["result"]["rolled_back"], rollback, "{beside}");
            assert_eq!(*base == *h.app.session.doc, rollback, "rollback {rollback}");
            let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());

            let (twin, here) = again_at_once(4, &base, &request);
            assert_eq!(untimed(&beside), untimed(&here), "rollback {rollback}");
            assert!(*doc == *twin.app.session.doc, "rollback {rollback}: the same design");
            assert_eq!(history, twin.app.session.undo.len(), "rollback {rollback}: the same history");
        }
    }

    /// #29189: a batch's measures run ahead on the copy, with its design changes. Before the window
    /// runs the batch, the bodies each measure reads (the plate after the first cut, after the
    /// second) are already measured, and the design the window finds shares them. The reply, the
    /// design and its history are those of the batch run at once on the window thread.
    #[test]
    fn a_batchs_measures_are_taken_beside_the_window() {
        let mut h = plate_with_holes(4);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let cut = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 150, -1], "axis": [0, 0, 1], "radius": 3, "height": 12, "operation": "cut"}});
        let measure = json!({"command": "inspect.measure", "params": {}});
        let request = json!({"commands": [cut(20.0), measure.clone(), cut(40.0), measure]});
        let base = h.app.session.doc.clone();
        let (left, reply) = offload(&mut h, &request);
        assert!(left.is_none(), "the batch leaves the window thread");
        worker_done(&mut h.app);
        let kept = match h.app.control_job.as_ref().map(|job| &job.work) {
            Some(Work::Ahead { commands, kept, .. }) => {
                assert_eq!(commands.len(), 4, "both cuts and both measures: {commands:?}");
                kept.clone()
            }
            _ => panic!("computed ahead"),
        };
        // Each design a measure reads, as the window's run will find it: measured already.
        let mut probe = h.app.session.scratch();
        probe.model.keep(Some(kept));
        for step in [cut(20.0), cut(40.0)] {
            probe.execute("solid.cylinder", &step["params"]).unwrap();
            let world = probe.world_state().unwrap();
            assert!(world.bodies.iter().all(|body| body.has_cached_measure()), "measured beside the window");
        }
        assert!(Arc::ptr_eq(&base, &h.app.session.doc), "nothing applied while it computes");
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once its evaluation is in");
        assert_eq!(beside["result"]["completed"], 4, "{beside}");
        let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());

        let (twin, here) = again_at_once(4, &base, &request);
        assert_eq!(untimed(&beside), untimed(&here));
        assert!(*doc == *twin.app.session.doc, "the same design");
        assert_eq!(history, twin.app.session.undo.len(), "the same history");
    }

    /// #32463: an agent searches the Browser in the middle of its batch. `browser.find` only reads
    /// the design, so the evaluation ahead passes over it as it passes over a measure: the cut and
    /// the measure after it are computed beside the window too, and the window's run of the batch
    /// computes no feature again. The evaluation ahead stopped at the search, and every step after
    /// it ran on the window thread. The reply, the design and its history are those of the batch
    /// run at once on the window thread.
    #[test]
    fn a_batch_computes_ahead_past_a_search_of_the_browser() {
        let mut h = plate_with_holes(4);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let cut = |x: f64| json!({"command": "solid.cylinder", "params": {"base": [x, 150, -1], "axis": [0, 0, 1], "radius": 3, "height": 12, "operation": "cut"}});
        let find = json!({"command": "browser.find", "params": {"kinds": ["body", "feature"]}});
        let measure = json!({"command": "inspect.measure", "params": {}});
        let ids = |request: &Value| ahead_commands("engine.batch", request).into_iter().map(|(c, _)| c).collect::<Vec<_>>();
        let request = json!({"commands": [cut(20.0), find.clone(), cut(40.0), measure.clone()]});
        assert_eq!(ids(&request), ["solid.cylinder", "solid.cylinder", "inspect.measure"], "the steps after the search are computed ahead");
        // A batch that starts with the search has its steps computed ahead too.
        assert_eq!(ids(&json!({"commands": [find, cut(20.0), measure]})), ["solid.cylinder", "inspect.measure"]);

        let base = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let (left, reply) = offload(&mut h, &request);
        assert!(left.is_none(), "the batch leaves the window thread");
        worker_done(&mut h.app);
        let kept = match h.app.control_job.as_ref().map(|job| &job.work) {
            Some(Work::Ahead { commands, kept, .. }) => {
                assert_eq!(commands.len(), 3, "both cuts and the measure: {commands:?}");
                kept.clone()
            }
            _ => panic!("computed ahead"),
        };
        // The design the measure reads, as the window's run will find it: measured already.
        let mut probe = h.app.session.scratch();
        probe.model.keep(Some(kept));
        for step in [cut(20.0), cut(40.0)] {
            probe.execute("solid.cylinder", &step["params"]).unwrap();
        }
        assert!(probe.world_state().unwrap().bodies.iter().all(|body| body.has_cached_measure()), "measured beside the window");
        assert!(Arc::ptr_eq(&base, &h.app.session.doc), "nothing applied while it computes");
        assert!(reply.try_recv().is_err());
        let recomputed = h.app.session.model.recomputed;
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once its evaluation is in");
        assert_eq!(beside["ok"], true, "{beside}");
        assert_eq!(beside["result"]["completed"], 4, "{beside}");
        assert_eq!(h.app.session.model.recomputed, recomputed, "the window computed no feature again");
        let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
        assert!(history > undo);

        let (twin, here) = again_at_once(4, &base, &request);
        assert_eq!(untimed(&beside), untimed(&here));
        assert!(*doc == *twin.app.session.doc, "the same design");
        assert_eq!(history, twin.app.session.undo.len(), "the same history");
    }

    /// The schemas `schema` stands for: itself, or what its references and alternatives name.
    fn schema_leaves<'a>(schema: &'a Value, defs: &'a Value, out: &mut Vec<&'a Value>) {
        if schema.get("type").is_some() {
            out.push(schema);
        }
        if let Some(name) = schema.get("$ref").and_then(Value::as_str).and_then(|r| r.rsplit('/').next()) {
            schema_leaves(&defs[name], defs, out);
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            for other in schema.get(key).and_then(Value::as_array).into_iter().flatten() {
                schema_leaves(other, defs, out);
            }
        }
    }

    /// Every command of the registry that takes `path` or `paths`: as text it names a file; as a
    /// list it names a placement or curves of the design, so it is no file, but for `paths` as a
    /// list of texts, which are files. A new command whose `path` is a list of texts fails here
    /// until it is known to name curves and not files.
    #[test]
    fn a_path_given_as_a_list_names_no_file_in_any_command() {
        let takes = |leaves: &[&Value], kind: &str| {
            leaves.iter().any(|leaf| match &leaf["type"] {
                Value::Array(kinds) => kinds.iter().any(|k| k == kind),
                one => one == kind,
            })
        };
        let (mut files, mut placements, mut curves) = (0, Vec::new(), Vec::new());
        for spec in solidcraft_engine_app::command_specs() {
            let Some(contract) = spec.contract else { continue };
            let schema = contract.input_schema().to_value();
            for key in ["path", "paths"] {
                let Some(property) = schema.get("properties").and_then(|p| p.get(key)) else { continue };
                let mut leaves = Vec::new();
                schema_leaves(property, &schema["$defs"], &mut leaves);
                if takes(&leaves, "string") {
                    files += 1;
                    assert!(names_a_file(&json!({key: "part.sc"})), "{}: `{key}` as text", spec.id);
                }
                let mut items = Vec::new();
                for list in leaves.iter().filter(|leaf| takes(&[**leaf], "array")) {
                    schema_leaves(&list["items"], &schema["$defs"], &mut items);
                }
                if takes(&items, "string") {
                    assert_eq!(names_a_file(&json!({key: ["one", "two"]})), key == "paths", "{}: `{key}` given as a list of texts", spec.id);
                    if key == "path" {
                        curves.push(spec.id);
                    }
                } else if takes(&leaves, "array") {
                    let list = if takes(&items, "array") { json!([[1], [1, 2]]) } else { json!([1, 2]) };
                    assert!(!names_a_file(&json!({key: list})), "{}: `{key}` given as a list, {list}", spec.id);
                    placements.push(spec.id);
                }
            }
        }
        curves.sort_unstable();
        assert_eq!(
            curves,
            ["solid.pattern.path", "solid.pipe", "solid.solid_sweep", "solid.sweep", "surface.sweep"],
            "the commands whose `path` is a list of curve ids; one whose `path` lists files must not be computed ahead"
        );
        assert!(files > 10, "commands that take a file's path: {files}");
        for id in ["occurrence.move", "component.activate", "browser.opacity"] {
            assert!(placements.contains(&id), "{id}: {placements:?}");
        }

        for params in [
            json!({"path": null}),
            json!({"paths": []}),
            json!({"paths": [[1], "b.sc"]}),
            json!({"path": [1], "file": "a.sc"}),
            json!({"files": [[1]]}),
        ] {
            assert!(names_a_file(&params), "{params}");
        }
        for path in [json!([1, 2]), json!("part.sc")] {
            let params = json!({"occurrence": 2, "path": path, "translate": [5, 0, 0]});
            assert_eq!(computes_ahead("occurrence.move", &params), path.is_array(), "{params}");
            assert_eq!(runs_on_a_copy("occurrence.move", &params), path.is_array(), "{params}");
        }
        assert!(!computes_ahead("component.extract", &json!({"component": 3, "path": "part.sc"})), "it writes the file");
    }

    /// A batch an agent sent: a sub-assembly turned and a part in it moved, each named by its
    /// `occurrence` and its placement `path`, then four parameters changed. All six steps are
    /// computed ahead beside the window, on the design shown and in a background tab, and the
    /// window's run of the batch computes no feature. It ran whole on the window thread, with
    /// nothing computed before. The reply, the design and its history are those of the batch run at
    /// once on the window thread.
    #[test]
    fn a_batch_that_moves_parts_by_their_placement_is_computed_ahead() {
        // How many features a step computed: none once they were computed ahead, by design.
        fn counts_left_out(reply: &Value) -> Value {
            match reply {
                Value::Object(o) => {
                    let kept = o.iter().filter(|(k, _)| !matches!(k.as_str(), "recomputed" | "restored"));
                    Value::Object(kept.map(|(k, v)| (k.clone(), counts_left_out(v))).collect())
                }
                Value::Array(a) => Value::Array(a.iter().map(counts_left_out).collect()),
                _ => reply.clone(),
            }
        }
        let assembly = || {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.preferences.agent_off_thread = true;
            for name in ["wide", "deep", "tall", "spare"] {
                h.app.run("parameters.add", json!({"name": name, "expression": "10 mm"})).unwrap();
            }
            // The first part of a design is grounded, so the ones moved come after it.
            h.app.run("component.create", json!({"name": "Base", "activate": false})).unwrap();
            let outer = h.app.run("component.create", json!({"name": "Outer", "activate": false})).unwrap();
            let inner = h.app.run("component.create", json!({"name": "Inner", "parent": outer["component"], "activate": true})).unwrap();
            h.app
                .run("solid.box", json!({"length": "wide", "width": "deep", "height": "tall", "operation": "new_body", "body_name": "Block"}))
                .unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            (h, outer["occurrence"].as_u64().unwrap(), inner["occurrence"].as_u64().unwrap())
        };
        let (mut twin, outer, inner) = assembly();
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let change = |name: &str, to: &str| step("parameters.change", json!({"expression": to, "name": name}));
        let request = json!({"commands": [
            step("occurrence.move", json!({
                "angle": "90 deg", "axis": [0, 0, 1], "occurrence": outer, "origin": [0, 0, 0], "path": [outer], "space": "world",
            })),
            step("occurrence.move", json!({"occurrence": inner, "path": [outer, inner], "space": "world", "translate": [5, 0, 0]})),
            change("wide", "20 mm"),
            change("deep", "15 mm"),
            change("tall", "12 mm"),
            change("spare", "8 mm"),
        ]});
        assert_eq!(ahead_commands("engine.batch", &request).len(), 6, "every step is computed ahead");

        twin.app.apply_off_thread = None;
        let (req, reply) = offload(&mut twin, &request);
        twin.app.run_control(&twin.ctx, req.expect("runs at once"));
        let here = reply.try_recv().expect("answered at once");
        assert_eq!(here["result"]["completed"], 6, "{here}");

        for background in [false, true] {
            let (mut h, ..) = assembly();
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            let base = h.app.session.doc.clone();
            let tab = h.app.docs.current_tab();
            let reply = if background {
                crate::documents::new_tab(&mut h.app);
                let (req, reply) = ControlRequest::new("engine.batch", request.clone());
                h.app.docs.slot_for_tab_mut(tab).unwrap().jobs.chat_jobs.held.push_back(req);
                h.app.drain_background_chat_jobs(&h.ctx);
                reply
            } else {
                let (left, reply) = offload(&mut h, &request);
                assert!(left.is_none(), "the batch leaves the window thread");
                reply
            };
            assert!(reply.try_recv().is_err(), "background {background}: the window did not run it at once");
            let job = if background { h.app.docs.slot_for_tab_mut(tab).unwrap().jobs.chat_jobs.job.as_mut() } else { h.app.control_job.as_mut() };
            let job = job.expect("the batch computes beside the window");
            assert!(matches!(&job.work, Work::Ahead { commands, .. } if commands.len() == 6), "background {background}");
            // Its worker is done, its result left for the frame that polls it.
            let result = job.done.recv().expect("the worker answers");
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(result).unwrap();
            job.done = done;

            let session = |h: &crate::scenario::Harness| {
                let session = if background { &h.app.docs.slot_for_tab(tab).unwrap().session } else { &h.app.session };
                (session.doc.clone(), session.undo.len(), session.model.recomputed)
            };
            let (doc, _, recomputed) = session(&h);
            assert!(Arc::ptr_eq(&base, &doc), "background {background}: nothing applied while it computes");
            h.app.poll_control_jobs(&h.ctx);
            let beside = reply.try_recv().expect("answered once its evaluation is in");
            assert_eq!(counts_left_out(&untimed(&beside)), counts_left_out(&untimed(&here)), "background {background}");
            let (doc, history, after) = session(&h);
            assert_eq!(after, recomputed, "background {background}: the window computed no feature");
            assert!(*doc == *twin.app.session.doc, "background {background}: the same design");
            assert_eq!(history, twin.app.session.undo.len(), "background {background}: the same history");
        }
    }

    /// #32463: every engine command the control channel answers as a read at once
    /// ([`READ_ONLY_COMMANDS`]) only reads for the evaluation ahead too, so a batch passes over it
    /// and the readings it starts with are answered on a copy. `browser.find` and
    /// `component.links` were said to change the design, and the evaluation ahead stopped there.
    #[test]
    fn a_batch_passes_over_every_read_only_command() {
        let none = json!({});
        let mut engine = 0;
        for command in READ_ONLY_COMMANDS.iter().copied() {
            let Some(id) = spec_id(command) else { continue };
            engine += 1;
            assert_eq!(solidcraft_engine::control_pending::command_effect(id, &none), solidcraft_control::Effect::ReadsOnly, "{id}");
            assert!(leaves_the_design(id, &none), "{id}");
            assert!(steady(id, &none), "{id}");
        }
        assert!(engine > 10, "the list names engine commands");
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        for first in [step("browser.find", json!({"text": "Plate"})), step("component.links", json!({}))] {
            let request = json!({"commands": [first, step("inspect.clearance", json!({}))]});
            assert_eq!(reads_ahead("engine.batch", &request).len(), 2, "{request}");
        }
        let request = json!({"commands": [step("pointcloud.deviation", json!({"mesh": "Scan", "body": "Box"}))]});
        assert_eq!(reads_ahead("engine.batch", &request).len(), 1, "a scan is measured ahead of the batch, on a copy");
    }

    /// #32483: a batch with `timings` has the readings it starts with answered on a copy, but a
    /// measure among them is left to the window: taken on the copy, it would leave the window's
    /// run of it a measure already taken, and its timing row the time of no work (#3340). Without
    /// times the copy takes it, as before. Either way the reply, the design and its history are
    /// those of the batch run at once on the window thread, and `total_ms` counts every row.
    #[test]
    fn a_timed_batch_leaves_its_measures_to_the_window() {
        let step = |command: &str| json!({"command": command, "params": {}});
        let measured = |app: &SolveApp| app.session.world_state().unwrap().bodies.iter().any(|body| body.has_cached_measure());
        for timed in [true, false] {
            let mut h = plate_with_holes(4);
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            let mut request = json!({"commands": [step("inspect.measure"), step("inspect.holes")]});
            if timed {
                request["timings"] = json!(true);
            }
            assert!(!measured(&h.app), "nothing measured yet");
            let base = h.app.session.doc.clone();
            let (left, reply) = offload(&mut h, &request);
            assert!(left.is_none(), "timed {timed}: the batch leaves the window thread");
            worker_done(&mut h.app);
            assert_eq!(measured(&h.app), !timed, "timed {timed}: the copy measures the bodies only in a batch without times");
            h.app.poll_control_jobs(&h.ctx);
            let beside = reply.try_recv().expect("answered once its readings are in");
            assert_eq!(beside["result"]["completed"], 2, "timed {timed}: {beside}");
            if timed {
                let rows = beside["result"]["timings"].as_array().cloned().unwrap_or_default();
                assert_eq!(rows.len(), 2, "{beside}");
                let sum: f64 = rows.iter().filter_map(|row| row["ms"].as_f64()).sum();
                let total = beside["result"]["total_ms"].as_f64().unwrap_or_default();
                assert!(total + 0.01 >= sum, "total_ms counts every row, the copy's too: {beside}");
            }
            let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());
            let (twin, here) = again_at_once(4, &base, &request);
            assert_eq!(untimed(&beside), untimed(&here), "timed {timed}");
            assert!(*doc == *twin.app.session.doc, "timed {timed}: the same design");
            assert_eq!(history, twin.app.session.undo.len(), "timed {timed}: the same history");
        }
    }

    /// #32483: the chip of a timed batch names the reading the copy answers. Such a batch computes
    /// no design change ahead, so the steps the copy runs are its readings alone; the chip read a
    /// cut after them as computed ahead too, and said `1/3 · ` with no name.
    #[test]
    fn a_timed_batch_names_the_reading_it_answers() {
        let h = crate::scenario::Harness::new();
        let language = &h.app.preferences.language;
        let step = |command: &str| json!({"command": command, "params": {}});
        let cut =
            json!({"command": "solid.cylinder", "params": {"base": [20, 20, -1], "axis": [0, 0, 1], "radius": 3, "height": 12, "operation": "cut"}});
        let request = json!({"commands": [step("inspect.clearance"), step("inspect.measure"), cut], "timings": true});
        let (reads, commands) = ahead_here("engine.batch", &request);
        assert_eq!((reads.len(), commands.len()), (2, 0), "the readings alone: {reads:?} {commands:?}");
        let steps = Steps::new_for(language, &request, &commands, reads.len());
        steps.now.store(1, Ordering::Relaxed);
        assert_eq!(steps.shown(), format!("1/3 · {}", label_for(language, "inspect.clearance")));
        steps.now.store(2, Ordering::Relaxed);
        assert_eq!(steps.shown(), format!("2/3 · {}", label_for(language, "inspect.measure")));
    }

    /// An agent exploring a mechanism sends a checkpoint, drives a joint and checks the clearance
    /// at each pose. The checks were passed over by the evaluation ahead and measured every pair
    /// on the window thread, which froze for minutes on a large assembly. They now run ahead with
    /// the drives: the window's run of the batch measures no pair, each comes from the pair cache
    /// the copy filled. The reply (but for how many pairs were reused), the design and its history
    /// are those of the batch run at once on the window thread.
    #[test]
    fn a_batchs_clearance_checks_are_measured_beside_the_window() {
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let batch = |arm: u64, follower: u64| {
            let clearance = step("inspect.clearance", json!({"clearance": 50}));
            let interference = step("inspect.interference", json!({}));
            json!({"commands": [
                step("edit.checkpoint", json!({})),
                step("joint.motion_link", json!({"a": arm, "b": follower, "ratio": 0.5})),
                step("joint.drive", json!({"joint": arm, "value": 30})),
                clearance.clone(),
                step("joint.drive", json!({"joint": arm, "value": 60})),
                clearance,
                interference,
            ]})
        };
        let (mut h, arm, follower) = crate::control::tests::joint_drive_design();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let request = batch(arm, follower);
        let ids: Vec<String> = ahead_commands("engine.batch", &request).into_iter().map(|(c, _)| c).collect();
        assert_eq!(
            ids,
            ["joint.motion_link", "joint.drive", "inspect.clearance", "joint.drive", "inspect.clearance", "inspect.interference"],
            "the checks are computed ahead with the drives"
        );
        let base = h.app.session.doc.clone();
        let (left, reply) = offload(&mut h, &request);
        assert!(left.is_none(), "the batch leaves the window thread");
        worker_done(&mut h.app);
        assert!(Arc::ptr_eq(&base, &h.app.session.doc), "nothing applied while it computes");
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once its evaluation is in");
        assert_eq!(beside["result"]["completed"], 7, "{beside}");
        for k in [3, 5] {
            let check = &beside["result"]["results"][k];
            let tested = check["pairs_tested"].as_u64().unwrap_or_default();
            assert!(tested > 0, "step {k} checks pairs: {check}");
            assert_eq!(check["pairs_reused"].as_u64(), Some(tested), "step {k}: the window measured no pair: {check}");
        }
        let (doc, history) = (h.app.session.doc.clone(), h.app.session.undo.len());

        let (mut twin, twin_arm, twin_follower) = crate::control::tests::joint_drive_design();
        twin.app.home.open = false;
        twin.app.apply_off_thread = None;
        assert!(*base == *twin.app.session.doc, "the design the batch was sent for");
        let (req, at_once) = offload(&mut twin, &batch(twin_arm, twin_follower));
        twin.app.run_control(&twin.ctx, req.expect("runs at once"));
        let here = at_once.try_recv().expect("answered at once");
        let unreused = |v: &Value| {
            let mut v = untimed(v);
            for k in [3, 5] {
                if let Some(check) = v["result"]["results"][k].as_object_mut() {
                    check.remove("pairs_reused");
                }
            }
            v
        };
        assert_eq!(unreused(&beside), unreused(&here));
        assert!(*doc == *twin.app.session.doc, "the same design");
        assert_eq!(history, twin.app.session.undo.len(), "the same history");
    }

    /// #25448 and #29189, measured (run with `--include-ignored`; prints one `MEASURE` line): how
    /// long the window thread is held by an agent's batch that measures a plate with 150 holes,
    /// cuts 20 more and measures again, and the time until its reply. Three ways:
    /// - at once, as `main` runs it (the measure first left nothing to compute ahead, so the
    ///   batch ran where it arrived, as it does with the preference off);
    /// - its cuts computed ahead and its measures left to the window, as #25448 does (the same
    ///   evaluation ahead without the measures);
    /// - its cuts and its measures computed ahead (this change).
    ///
    /// The median of three runs of each, each on a design of its own, in turns that start with
    /// each in turn.
    #[test]
    #[ignore = "measurement"]
    fn measure_the_window_held_by_a_measure_first_batch() {
        const HOLES: u32 = 150;
        const CUTS: u32 = 20;
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let median = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let request = measure_first_batch(CUTS, None);
        let mut here = Vec::new();
        // (arrival frame, run frame, time to reply) for the cuts alone ahead, then everything.
        let mut ahead: [(Vec<f64>, Vec<f64>, Vec<f64>); 2] = Default::default();
        for round in 0..9 {
            let way = (round + round / 3) % 3;
            let mut h = plate_with_holes(HOLES);
            if way == 0 {
                h.app.apply_off_thread = None;
                let (req, reply) = offload(&mut h, &request);
                let req = req.expect("runs at once");
                let start = std::time::Instant::now();
                h.app.run_control(&h.ctx, req);
                here.push(ms(start.elapsed()));
                assert_eq!(reply.try_recv().unwrap()["result"]["completed"], CUTS + 2);
                continue;
            }
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            let start = std::time::Instant::now();
            let reply = if way == 1 {
                let (req, reply) = ControlRequest::new("engine.batch", request.clone());
                assert!(req.ticket.take());
                let cuts: Vec<_> = ahead_commands("engine.batch", &request).into_iter().filter(|(c, _)| !measures_bodies(c)).collect();
                let (work, done, steps) = begin_ahead(&h.app, &req, cuts, 0).expect("computes ahead");
                req.ticket.computing(false);
                h.app.control_job = Some(ControlJob { label: String::new(), req, work, done, started: crate::now_ms(), steps: Some(steps) });
                reply
            } else {
                let (left, reply) = offload(&mut h, &request);
                assert!(left.is_none());
                reply
            };
            let (arrive, run, total) = &mut ahead[way - 1];
            arrive.push(ms(start.elapsed()));
            worker_done(&mut h.app);
            let at = std::time::Instant::now();
            h.app.poll_control_jobs(&h.ctx);
            run.push(ms(at.elapsed()));
            total.push(ms(start.elapsed()));
            assert_eq!(reply.try_recv().unwrap()["result"]["completed"], CUTS + 2);
        }
        let here = median(here);
        let [cuts, all] = ahead.map(|(a, r, t)| (median(a), median(r), median(t)));
        println!(
            "MEASURE #29189 plate {HOLES} holes, measure + {CUTS} cuts + measure: at once (main) window held {here:.0} ms (= time to reply); \
             cuts ahead, measures on the window (#25448): arrival {:.1} ms, run {:.1} ms, reply {:.0} ms; \
             cuts and measures ahead (#29189): arrival {:.1} ms, run {:.1} ms, reply {:.0} ms",
            cuts.0, cuts.1, cuts.2, all.0, all.1, all.2
        );
    }

    /// A stale-design refusal from the plugin worker keeps its class, so the foreground and the
    /// background tab paths both answer `stale_revision` and keep the last failure (#30451).
    #[test]
    fn a_worker_stale_refusal_keeps_its_class() {
        let token = solidcraft_engine::Session::default().design_token();
        let stale = solidcraft_engine::plugin::HostError::StaleRevision { expected: token.clone(), actual: token.clone() };
        let error = plugin_run_error(stale.into());
        assert_eq!(error.stale, Some((token.clone(), token)));
        assert!(plugin_run_error(solidcraft_engine::EngineError::Other("trap".into())).stale.is_none());
    }

    /// #33320: `discarded_batch` stays coherent with `coalesce_edits`: a dry-run batch with
    /// `coalesce_edits: true` and a mixed deferrable run (`parameters.change` + `timeline.edit` /
    /// `timeline.delete`) stays on the window path (`None`), while without `coalesce_edits` a
    /// non-consecutive edit pair still runs on a copy (`Some`).
    #[test]
    fn discarded_batch_stays_on_window_when_coalesce_edits_defers_mixed_run() {
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "parameters.add", "params": {"name": "w", "expression": "10 mm"}}));
        let box_id =
            h.call("engine.execute", json!({"command": "solid.box", "params": {"length": "w", "width": 10, "height": 10}}))["result"]["feature"]
                .as_u64()
                .unwrap();
        let mixed = json!([
            {"command": "parameters.change", "params": {"name": "w", "expression": "20 mm"}},
            {"command": "timeline.edit", "params": {"feature": box_id, "set": {"height": "15"}}},
        ]);
        let (req_coalesced, _) = ControlRequest::new("engine.batch", json!({"commands": mixed, "discard": true, "coalesce_edits": true}));
        assert!(discarded_batch(&h.app.session, &req_coalesced).is_none(), "mixed run deferred by coalesce_edits:true must stay on the window path");
        let (req_default, _) = ControlRequest::new("engine.batch", json!({"commands": mixed, "discard": true}));
        assert!(
            discarded_batch(&h.app.session, &req_default).is_some(),
            "default (coalesce_edits:false) does not defer param+edit and still runs on a copy"
        );
        let no_run = json!([
            {"command": "parameters.change", "params": {"name": "w", "expression": "20 mm"}},
            {"command": "inspect.measure", "params": {}},
        ]);
        let (req_no_run, _) = ControlRequest::new("engine.batch", json!({"commands": no_run, "discard": true, "coalesce_edits": true}));
        assert!(
            discarded_batch(&h.app.session, &req_no_run).is_some(),
            "coalesce_edits:true with no consecutive deferrable edits still runs on a copy"
        );
    }

    /// #33320 (4946634048): `Ahead` keeps each step's original position from `batch_ahead` so
    /// skipping a read-only step (`parameters.list` or `select.clear`) never coalesces edits
    /// across it; when the window runs the batch it reuses every intermediate state (`recomputed: 0`).
    #[test]
    fn ahead_evaluation_does_not_coalesce_across_skipped_steps() {
        for use_coalesce_edits in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            h.app.run("parameters.add", json!({"name": "w", "expression": "10 mm"})).unwrap();
            h.app.run("solid.box", json!({"length": "w", "width": 10, "height": 10, "body_name": "B1"})).unwrap();
            // Both edits are on the same box: the state between them is only in the cache when the
            // copy evaluated it.
            let b1 = h.app.session.doc.features[0].id;

            let request = if use_coalesce_edits {
                json!({
                    "coalesce_edits": true,
                    "commands": [
                        {"command": "parameters.change", "params": {"name": "w", "expression": "24 mm"}},
                        {"command": "parameters.list", "params": {}},
                        {"command": "timeline.edit", "params": {"feature": b1, "set": {"height": "14"}}},
                    ]
                })
            } else {
                json!({
                    "commands": [
                        {"command": "timeline.edit", "params": {"feature": b1, "set": {"height": "14"}}},
                        {"command": "select.clear", "params": {}},
                        {"command": "timeline.edit", "params": {"feature": b1, "set": {"height": "20"}}},
                    ]
                })
            };

            let (left, reply) = offload(&mut h, &request);
            assert!(left.is_none(), "coalesce_edits={use_coalesce_edits}: batch leaves the window thread");
            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            let beside = reply.try_recv().expect("answered once evaluation ahead finishes");
            assert_eq!(beside["result"]["completed"], 3, "coalesce_edits={use_coalesce_edits}: {beside}");
            for idx in [0usize, 2usize] {
                let res = &beside["result"]["results"][idx];
                assert_eq!(
                    res["recomputed"], 0,
                    "coalesce_edits={use_coalesce_edits}: step {idx} must be satisfied from Ahead cache without recomputing on window: {res}"
                );
                assert!(
                    res["restored"].as_u64().unwrap_or(0) >= 1,
                    "coalesce_edits={use_coalesce_edits}: step {idx} must restore cached features: {res}"
                );
            }
        }
    }

    /// Kept measurements (#39287) a batch lists are measured on the copy that answers it ahead, not
    /// by the window's run of the batch, and the answer is the one the window gives.
    #[test]
    fn a_batch_lists_the_kept_measurements_from_the_copy() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"body_name": "Block", "length": 20, "width": 10, "height": 5})).unwrap();
        let items = json!([{"type": "face", "body": "Block", "at": [0, 5, 2]}, {"type": "face", "body": "Block", "at": [20, 5, 2]}]);
        h.app.run("measurement.add", json!({"value": "distance", "items": items})).unwrap();
        h.app.run("timeline.edit", json!({"feature": h.app.session.doc.features[0].id, "set": {"length": "25"}})).unwrap();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let request = json!({"commands": [{"command": "measurement.list", "params": {}}]});
        assert!(steady("measurement.list", &json!({})) && answered_ahead("measurement.list", &json!({})));
        let (left, reply) = offload(&mut h, &request);
        assert!(left.is_none(), "the batch leaves the window thread");
        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once its reading is in");
        assert_eq!(beside["result"]["completed"], 1, "{beside}");
        let here = h.app.run("measurement.list", json!({})).unwrap();
        assert_eq!(here["measurements"][0]["mm"], 25.0, "{here}");
        assert_eq!(untimed(&beside["result"]["results"][0]["measurements"]), untimed(&here["measurements"]), "{beside}");
    }

    /// A measurement kept or picked anew is measured on a copy first, alone and in a batch: the
    /// window only takes it into the design, and gives the number as one step to undo.
    #[test]
    fn a_kept_measurement_is_measured_ahead_of_the_window() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"body_name": "Block", "length": 20, "width": 10, "height": 5})).unwrap();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let face = |at: [f64; 3]| json!({"type": "face", "body": "Block", "at": at});
        let undo = h.app.session.undo.len();
        let send = |h: &mut crate::scenario::Harness, command: &str, params: Value| {
            let (req, reply) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
            assert!(req.ticket.take());
            assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "{command} leaves the window thread");
            assert!(matches!(&h.app.control_job, Some(ControlJob { work: Work::Ahead { commands, .. }, .. }) if commands.len() == 1));
            assert!(reply.try_recv().is_err(), "{command} is answered once it is measured");
            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            reply.try_recv().expect("answered")["result"].clone()
        };
        let made = send(&mut h, "measurement.add", json!({"value": "distance", "items": [face([0.0, 5.0, 2.0]), face([20.0, 5.0, 2.0])]}));
        assert_eq!((&made["state"], &made["mm"]), (&json!("ok"), &json!(20.0)), "{made}");
        let edit = json!({"measurement": made["id"], "items": [face([10.0, 0.0, 2.0]), face([10.0, 10.0, 2.0])]});
        let edited = send(&mut h, "measurement.edit", edit.clone());
        assert_eq!((&edited["id"], &edited["mm"]), (&made["id"], &json!(10.0)), "{edited}");
        assert_eq!((h.app.session.doc.measurements.len(), h.app.session.undo.len()), (1, undo + 2));
        let batch = json!({"commands": [{"command": "measurement.edit", "params": edit}]});
        assert_eq!(ahead_commands("engine.batch", &batch).len(), 1);
        assert!(!computes_ahead("measurement.delete", &json!({"measurement": 1})), "it measures nothing");
    }

    #[test]
    fn uncoloured_compare_runs_ahead_in_a_batch_while_coloured_compare_stays_on_window() {
        let two_boxes = || {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", json!({"body_name": "Before", "length": 20, "width": 10, "height": 5})).unwrap();
            h.app
                .run("solid.box", json!({"body_name": "After", "corner": [0, 0, 1], "length": 20, "width": 10, "height": 5, "operation": "new_body"}))
                .unwrap();
            h
        };
        let mut h = two_boxes();

        // A coloured compare adds face appearances (an undo step), so steady/reads_ahead stop before it.
        let classify = json!({"command": "inspect.classify_points", "params": {"body": "Before", "points": [[1, 1, 1]]}});
        let coloured = json!({"command": "inspect.compare", "params": {"a": "Before", "b": "After", "color": true}});
        let coloured_batch = json!({"commands": [classify.clone(), coloured.clone()]});
        assert!(!steady("inspect.compare", &json!({"a": "Before", "b": "After", "color": true})));
        // Parameter variants are read ahead too, but not when one is exported: that writes files.
        assert!(steady("inspect.parameter_variants", &json!({"variants": []})));
        assert!(!steady("inspect.parameter_variants", &json!({"variants": [], "export": {"variant": "Wide", "paths": ["wide.stl"]}})));
        assert_eq!(reads_ahead("engine.batch", &coloured_batch).len(), 1);
        assert_eq!(
            solidcraft_engine::control_pending::command_effect("inspect.compare", &json!({"a": "Before", "b": "After", "color": true})),
            solidcraft_control::Effect::Changes
        );

        // An uncoloured compare in a batch is answered ahead on a copy and matches running inline.
        let uncoloured = json!({"command": "inspect.compare", "params": {"a": "Before", "b": "After", "measure_regions": false}});
        let uncoloured_batch = json!({"commands": [uncoloured]});
        assert_eq!(reads_ahead("engine.batch", &uncoloured_batch).len(), 1);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let (left, reply) = offload(&mut h, &uncoloured_batch);
        assert!(left.is_none(), "uncoloured compare batch leaves the window thread");
        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered once its reading is in");
        assert_eq!(beside["result"]["completed"], 1, "{beside}");
        let undo_len = h.app.session.undo.len();

        // The same two boxes, with the batch run at once on the window thread.
        let mut twin = two_boxes();
        twin.app.apply_off_thread = None;
        let (req, here) = offload(&mut twin, &uncoloured_batch);
        twin.app.run_control(&twin.ctx, req.expect("runs at once"));
        let here = here.try_recv().expect("answered at once");
        assert_eq!(untimed(&beside), untimed(&here));
        assert!(*h.app.session.doc == *twin.app.session.doc);
        assert_eq!(undo_len, twin.app.session.undo.len());
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn bg_worker_done(slot: &mut crate::documents::DocSlot) {
        let job = slot.jobs.chat_jobs.job.as_mut().expect("background job computing");
        let result = job.done.recv().expect("background worker answers");
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(result).unwrap();
        job.done = done;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn restore_checkpoint_scene() -> (crate::scenario::Harness, u64, u64) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        h.app.run("parameters.add", json!({"name": "len", "expression": "40 mm"})).unwrap();
        h.app.run("solid.box", json!({"length": "len", "width": 20, "height": 10})).unwrap();
        let cp1 = h.app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].as_u64().unwrap();
        h.app.run("parameters.change", json!({"name": "len", "expression": "70 mm"})).unwrap();
        let cp2 = h.app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].as_u64().unwrap();
        h.app.run("parameters.change", json!({"name": "len", "expression": "90 mm"})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        (h, cp1, cp2)
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn foreground_restore_checkpoint_runs_off_thread_for_keep_false_and_true() {
        for keep in [false, true] {
            let (mut h, cp1, _cp2) = restore_checkpoint_scene();
            let (mut twin, twin_cp1, _twin_cp2) = restore_checkpoint_scene();
            assert_eq!(cp1, twin_cp1);
            let doc_before = h.app.session.doc.clone();
            let eval_before = h.app.session.eval_count();
            let recomputed_before = h.app.session.model.recomputed;
            *h.app.session.model.cache.lock().unwrap() = Default::default();

            let params = json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1, "keep": keep}});
            let (req, reply) = ControlRequest::new("engine.execute", params.clone());
            assert!(req.ticket.take());
            let left = h.app.offload_control_into(&h.ctx, req, JobTarget::App);
            assert!(left.is_none(), "keep {keep}: restore_checkpoint leaves the window thread");
            assert!(
                matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::RestoreCheckpoint { .. })),
                "keep {keep}: scheduled as Work::RestoreCheckpoint"
            );
            assert!(Arc::ptr_eq(&doc_before, &h.app.session.doc), "keep {keep}: nothing applied while computing");

            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            let beside = reply.try_recv().expect("answered once worker finished");
            assert_eq!(beside["ok"], true, "keep {keep}: {beside}");
            assert_eq!(beside["result"]["restored"], true, "keep {keep}: {beside}");
            assert_eq!(h.app.session.eval_count(), eval_before, "keep {keep}: refresh() must not re-run on window thread");
            assert!(h.app.session.model.recomputed > recomputed_before, "keep {keep}: cold restore evaluated on worker");
            let world = h.app.session.cached_world_state().expect("keep: world state warmed off thread");
            assert!(!world.bodies.is_empty(), "keep {keep}: restored bodies exist");
            assert!(
                world.bodies.iter().all(|b| b.cached_mesh().is_some()),
                "keep {keep}: worker warmed display meshes at view quality before adoption"
            );

            twin.app.apply_off_thread = None;
            let (sync_req, sync_reply) = ControlRequest::new("engine.execute", params.clone());
            assert!(sync_req.ticket.take());
            let sync_left = twin.app.offload_control_into(&twin.ctx, sync_req, JobTarget::App);
            twin.app.run_control(&twin.ctx, sync_left.expect("sync fallback"));
            let here = sync_reply.try_recv().expect("sync answered");

            assert_eq!(untimed(&beside), untimed(&here), "keep {keep}: reply matches sync");
            assert!(*h.app.session.doc == *twin.app.session.doc, "keep {keep}: doc matches sync");
            assert_eq!(h.app.session.undo.len(), twin.app.session.undo.len(), "keep {keep}: undo matches sync");
            assert_eq!(h.app.session.redo.len(), twin.app.session.redo.len(), "keep {keep}: redo matches sync");
            assert_eq!(h.app.session.checkpoint_ids(), twin.app.session.checkpoint_ids(), "keep {keep}: checkpoints match sync");

            if keep {
                // A previous `keep: true` stored `Some(Arc::new(None))` when no Form existed; a
                // second restore of that checkpoint must still run off-thread.
                let (again_req, again_reply) = ControlRequest::new("engine.execute", params);
                assert!(again_req.ticket.take());
                assert!(h.app.offload_control_into(&h.ctx, again_req, JobTarget::App).is_none());
                assert!(matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::RestoreCheckpoint { .. })));
                worker_done(&mut h.app);
                h.app.poll_control_jobs(&h.ctx);
                assert_eq!(again_reply.try_recv().expect("second keep restore")["ok"], true);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_tab_restore_checkpoint_runs_off_thread_without_switching_tabs() {
        let (mut h, cp1, cp2) = restore_checkpoint_scene();
        let bg_doc = h.app.session.document_id.clone();
        let bg_expected_undo = h.app.session.undo.len() - 1;
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.sphere", json!({"diameter": 8})).unwrap();
        let active_doc = h.app.session.document_id.clone();
        let active_doc_arc = h.app.session.doc.clone();
        assert_ne!(active_doc, bg_doc);

        let bg_eval_before = h.app.docs.slot(0).unwrap().session.eval_count();
        let bg_doc_before = h.app.docs.slot(0).unwrap().session.doc.clone();
        *h.app.docs.slot(0).unwrap().session.model.cache.lock().unwrap() = Default::default();
        assert_eq!(h.app.docs.slot(0).unwrap().session.checkpoint_ids(), vec![cp1, cp2]);

        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (mut req, reply) = ControlRequest::new(
            "engine.execute",
            json!({"document": bg_doc, "command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}, "param_check": "warn"}),
        );
        req.chat_turn = Some(Arc::new(std::sync::atomic::AtomicBool::new(true)));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        // On a busy machine the tab's feature checks can outlast one frame: the restore waits held.
        for _ in 0..5000 {
            h.app.drain_background_chat_jobs(&h.ctx);
            if h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        assert_eq!(h.app.session.document_id, active_doc, "active tab must not switch");
        assert!(Arc::ptr_eq(&h.app.session.doc, &active_doc_arc), "active tab doc untouched");
        {
            let slot = h.app.docs.slot_mut(0).unwrap();
            assert!(
                matches!(slot.jobs.chat_jobs.job.as_ref().map(|j| &j.work), Some(Work::RestoreCheckpoint { .. })),
                "background tab runs Work::RestoreCheckpoint: answered {:?}, {} held, features checked {}, checks waited for {}",
                reply.try_recv().ok(),
                slot.jobs.chat_jobs.held.len(),
                !slot.session.model.checking_features(),
                slot.jobs.chat_jobs.checks_waiting
            );
            assert!(Arc::ptr_eq(&slot.session.doc, &bg_doc_before), "nothing applied while worker computes");
            bg_worker_done(slot);
        }
        h.app.poll_control_jobs(&h.ctx);
        let got = reply.try_recv().expect("background restore answered");
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(got["result"]["restored"], true, "{got}");
        assert_eq!(got["param_check"], "warn", "{got}");
        assert_eq!(h.app.session.document_id, active_doc, "active tab stayed active");

        let slot = h.app.docs.slot(0).unwrap();
        assert_eq!(slot.session.eval_count(), bg_eval_before, "background refresh() must not re-run on window thread");
        assert!(!Arc::ptr_eq(&slot.session.doc, &bg_doc_before), "background doc updated");
        assert!(slot.session.checkpoint_ids().is_empty(), "keep: false consumed cp1 and cp2");
        assert_eq!(slot.session.undo.len(), bg_expected_undo, "background undo restored");
        assert_eq!(slot.session.redo.len(), 0, "background redo restored");
        let bg_world = slot.session.cached_world_state().expect("background world state warmed off thread");
        assert!(!bg_world.bodies.is_empty(), "background restored bodies exist");
        assert!(
            bg_world.bodies.iter().all(|b| b.cached_mesh().is_some()),
            "background restore worker warmed display meshes at view quality before adoption"
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn restore_checkpoint_fallbacks_stay_synchronous() {
        let (mut h, cp1, _cp2) = restore_checkpoint_scene();

        // forget: true
        let (req, _) =
            ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1, "forget": true}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_some(), "forget: true stays synchronous");

        // invalid params and missing checkpoint
        for params in [json!({"checkpoint": "not-an-id"}), json!({"checkpoint": cp1, "keep": "yes"}), json!({}), json!({"checkpoint": 9999})] {
            let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": params}));
            assert!(req.ticket.take());
            assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_some(), "fallback for {params}");
        }

        // agent_off_thread = false
        h.app.preferences.agent_off_thread = false;
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_some(), "agent_off_thread=false stays synchronous");
        h.app.preferences.agent_off_thread = true;

        // session.provisional
        h.app.session.provisional = true;
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_some(), "provisional stays synchronous");
        h.app.session.provisional = false;

        // active Form editor
        h.app.run("form.prototype.create", json!({"primitive": "box"})).unwrap();
        let cp_form = h.app.run("edit.checkpoint", json!({})).unwrap()["checkpoint"].as_u64().unwrap();
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_some(), "active Form stays synchronous");

        // checkpoint capturing a Form, even after the Form closes
        h.app.run("form.prototype.commit", json!({"tolerance": 0.05})).unwrap();
        assert!(h.app.session.forms_prototype.is_none());
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp_form}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_some(), "checkpoint with Form stays synchronous");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn restore_checkpoint_cancel_stops_worker_and_leaves_state_unchanged() {
        let (mut h, cp1, cp2) = restore_checkpoint_scene();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let doc_before = h.app.session.doc.clone();
        let undo_before = h.app.session.undo.len();

        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
        let job = h.app.control_job.as_ref().expect("restore job spawned");
        job.req.ticket.cancel();
        let _ = gate_tx.send(());
        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);

        let got = reply.try_recv().expect("cancelled reply");
        assert_eq!(got["ok"], false, "{got}");
        assert_eq!(got["stopped"], true, "{got}");
        assert!(Arc::ptr_eq(&h.app.session.doc, &doc_before), "cancelled restore must not mutate doc");
        assert_eq!(h.app.session.undo.len(), undo_before);
        assert_eq!(h.app.session.checkpoint_ids(), vec![cp1, cp2]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn restore_checkpoint_stale_mutation_retries_then_refuses_without_clobbering() {
        // Part A: stale revision retries and adopts cleanly.
        let (mut h, cp1, _cp2) = restore_checkpoint_scene();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));

        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
        let _ = gate_tx.send(());
        worker_done(&mut h.app);
        // Mutate the design while worker 0 was finishing.
        h.app.run("parameters.change", json!({"name": "len", "expression": "100 mm"})).unwrap();
        h.app.poll_control_jobs(&h.ctx);
        assert!(
            matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::RestoreCheckpoint { tries: 1, .. })),
            "stale mutation must trigger retry"
        );
        let _ = gate_tx.send(());
        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);
        let got = reply.try_recv().expect("retry reply");
        assert_eq!(got["ok"], true, "{got}");
        assert!(h.app.session.checkpoint_ids().is_empty());

        // Part B: repeated mutations exhaust MAX_TRIES and refuse without clobbering newer doc.
        let (mut h, cp1, _cp2) = restore_checkpoint_scene();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
        let mut latest_doc = h.app.session.doc.clone();
        for attempt in 0..=MAX_TRIES {
            let _ = gate_tx.send(());
            worker_done(&mut h.app);
            let expr = format!("{} mm", 105 + u32::from(attempt) * 5);
            h.app.run("parameters.change", json!({"name": "len", "expression": expr})).unwrap();
            latest_doc = h.app.session.doc.clone();
            h.app.poll_control_jobs(&h.ctx);
        }
        let got = reply.try_recv().expect("refused after MAX_TRIES");
        assert_eq!(got["ok"], false, "{got}");
        assert!(got["error"].as_str().is_some_and(|e| e.contains("the design changed while")), "{got}");
        assert!(Arc::ptr_eq(&h.app.session.doc, &latest_doc), "newer doc must stay untouched");

        // Part C: target checkpoint dropped while in flight refuses without clobbering.
        let (mut h, cp1, cp2) = restore_checkpoint_scene();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
        let _ = gate_tx.send(());
        worker_done(&mut h.app);
        h.app.run("edit.restore_checkpoint", json!({"checkpoint": cp1, "forget": true})).unwrap();
        let kept_doc = h.app.session.doc.clone();
        h.app.poll_control_jobs(&h.ctx);
        let got = reply.try_recv().expect("refused after checkpoint forgotten");
        assert_eq!(got["ok"], false, "{got}");
        assert!(Arc::ptr_eq(&h.app.session.doc, &kept_doc), "doc must stay untouched");
        assert_eq!(h.app.session.checkpoint_ids(), vec![cp2]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn restore_checkpoint_prunes_active_component_and_keeps_revision_monotonic_across_tab_switch() {
        let (mut h, cp1, _cp2) = restore_checkpoint_scene();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        h.app.run("component.create", json!({"name": "Sub"})).unwrap();
        assert_ne!(h.app.session.active_component, 0, "component.create activates the new component");

        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "edit.restore_checkpoint", "params": {"checkpoint": cp1}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());

        // Simulate a tab switch advancing revision/visibility_revision while the worker computes.
        for _ in 0..4 {
            let before = h.app.session.revision;
            h.app.session.invalidate_view(before);
            h.app.control_job.as_mut().expect("restore job").view_changed(before, h.app.session.revision);
        }
        let prev_rev = h.app.session.revision;
        let prev_auth = h.app.session.authoring_revision();

        let _ = gate_tx.send(());
        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);

        let got = reply.try_recv().expect("restore reply after tab switch");
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(h.app.session.active_component, 0, "dangling active_component must be pruned");
        assert!(h.app.session.active_occurrence_path.is_none(), "dangling active_occurrence_path must be pruned");
        assert!(h.app.session.cached_world_state().is_some(), "warmed world_cache must remain valid");
        assert!(h.app.session.revision > prev_rev, "revision must stay strictly monotonic across tab switch");
        assert!(h.app.session.authoring_revision() >= prev_auth, "authoring_revision must not regress across tab switch");
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn add_plate_component(session: &mut solidcraft_engine::Session) -> u64 {
        session.execute("component.create", &json!({"name": "Plate"})).unwrap();
        session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 5})).unwrap();
        session.execute("component.activate", &json!({"component": "root"})).unwrap();
        session.doc.components.iter().find(|c| c.name == "Plate").unwrap().id
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn foreground_extract_component_runs_off_thread_writes_file_and_links() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = false;
        let plate = add_plate_component(&mut h.app.session);
        h.app.cam.distance = 250.0;
        let camera = h.app.cam;
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let file = h.dir.join("plate.solidcraft");
        let before = h.app.session.doc.clone();
        let undo_before = h.app.session.undo.len();
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({"command": "component.extract", "params": {"component": "Plate", "path": file}}));
        assert!(!req.app_only);
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.control_job.is_some(), "component.extract must leave the window thread even when agent_off_thread is false");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc), "nothing applied before worker completes");

        let got = frames_until(&mut h, &reply);
        assert_eq!(got["ok"], true, "{got}");
        assert!(file.exists(), "extracted design file must exist on disk");
        assert_eq!(h.app.cam, camera, "foreground component.extract must preserve the viewport camera");
        assert!(h.app.pending_fit.is_none(), "foreground component.extract must not schedule a refit");
        let link = h.app.session.doc.links.get(&plate).expect("component must become a link");
        assert!(solidcraft_engine::plugin::link_read_scope(&link.path).is_none(), "non-app_only request must not record a process-wide link scope");
        assert_eq!(h.app.session.undo.len(), undo_before + 1, "extract must preserve undo step");

        let (undo_req, undo_reply) = ControlRequest::new("engine.execute", json!({"command": "edit.undo", "params": {}}));
        tx.send(undo_req).unwrap();
        let undone = frames_until(&mut h, &undo_reply);
        assert_eq!(undone["ok"], true, "{undone}");
        assert!(!h.app.session.doc.links.contains_key(&plate), "undo must remove the extracted link");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_tab_extract_component_runs_off_thread_without_switching_tabs() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = None;
        h.app.preferences.agent_off_thread = false;
        let plate = add_plate_component(&mut h.app.session);
        let bg_doc = h.app.session.document_id.clone();
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        assert_eq!((h.app.docs.count(), h.app.docs.active), (2, 1));
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let file = h.dir.join("bg-plate.solidcraft");
        let bg_before = h.app.docs.slot(0).unwrap().session.doc.clone();
        let bg_undo_before = h.app.docs.slot(0).unwrap().session.undo.len();
        let active_before = h.app.session.doc.clone();
        let (req, reply) = ControlRequest::new(
            "engine.execute",
            json!({"document": bg_doc, "command": "component.extract", "params": {"component": "Plate", "path": file}}),
        );
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        let slot = h.app.docs.slot(0).unwrap();
        assert!(slot.jobs.chat_jobs.job.is_some(), "background component.extract must run off-thread");
        assert!(Arc::ptr_eq(&bg_before, &slot.session.doc), "nothing applied before worker completes");
        assert_eq!(h.app.docs.active, 1, "active tab must remain active");

        let got = frames_until(&mut h, &reply);
        assert_eq!(got["ok"], true, "{got}");
        assert!(file.exists(), "extracted design file must exist on disk");
        assert_eq!(h.app.docs.active, 1, "active tab must not switch");
        assert!(Arc::ptr_eq(&active_before, &h.app.session.doc), "active tab design must stay untouched");
        let slot = h.app.docs.slot(0).unwrap();
        assert!(slot.session.doc.links.contains_key(&plate), "background tab component must become a link");
        assert_eq!(slot.session.undo.len(), bg_undo_before + 1, "extract must preserve undo step");

        let (undo_req, undo_reply) = ControlRequest::new("engine.execute", json!({"document": bg_doc, "command": "edit.undo", "params": {}}));
        tx.send(undo_req).unwrap();
        let undone = frames_until(&mut h, &undo_reply);
        assert_eq!(undone["ok"], true, "{undone}");
        assert!(!h.app.docs.slot(0).unwrap().session.doc.links.contains_key(&plate), "undo must remove the extracted link");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn extract_component_does_not_rerun_when_design_changes_while_running() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = false;
        let _plate = add_plate_component(&mut h.app.session);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let file = h.dir.join("stale-plate.solidcraft");
        let before = h.app.session.doc.clone();
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({"command": "component.extract", "params": {"component": "Plate", "path": file}}));
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.control_job.is_some(), "component.extract must wait on worker");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert!(!file.exists(), "file must not exist before worker runs");

        h.app.run("solid.box", json!({"corner": [40, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"})).unwrap();
        let edited = h.app.session.doc.clone();
        let edited_bodies = crate::open_meshing::session_world(&h.app.session).bodies.len();
        drop(gate_tx);

        let got = frames_until(&mut h, &reply);
        assert_eq!(got["ok"], false, "{got}");
        assert!(
            got["error"].as_str().is_some_and(|e| e.contains("may already have been written")),
            "stale error must note file may already have been written: {got}"
        );
        assert!(h.app.control_job.is_none(), "must not re-run component.extract after design changed");
        assert!(file.exists(), "worker ran once and wrote the extracted file");
        assert!(Arc::ptr_eq(&edited, &h.app.session.doc), "owning design must keep the newer edit");
        assert!(h.app.session.doc.links.is_empty(), "stale extract must not link the edited design");
        assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), edited_bodies);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn extract_component_honors_allow_paths_and_cancel() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = false;
        let _plate = add_plate_component(&mut h.app.session);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let allowed = h.dir.join("allowed");
        std::fs::create_dir_all(&allowed).unwrap();
        let outside = h.dir.join("outside.solidcraft");
        let before = h.app.session.doc.clone();
        let (req, reply) = ControlRequest::new(
            "engine.execute",
            json!({"command": "component.extract", "params": {"component": "Plate", "path": outside}, "allow_paths": [allowed]}),
        );
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        let got = frames_until(&mut h, &reply);
        assert_eq!(got["ok"], false, "{got}");
        assert!(got["error"].as_str().is_some_and(|e| e.contains("outside the folders this agent may use")), "{got}");
        assert!(!outside.exists(), "refused extract must not write outside allow_paths");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert!(h.app.session.doc.links.is_empty());

        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let cancelled = h.dir.join("cancelled.solidcraft");
        let (cancel_req, cancel_reply) =
            ControlRequest::new("engine.execute", json!({"command": "component.extract", "params": {"component": "Plate", "path": cancelled}}));
        let ticket = Arc::clone(&cancel_req.ticket);
        tx.send(cancel_req).unwrap();
        h.app.drain_control(&h.ctx);
        assert!(h.app.control_job.is_some(), "component.extract must run on a worker");
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));

        ticket.cancel();
        h.app.poll_control_jobs(&h.ctx);
        let cancelled_got = cancel_reply.try_recv().expect("cancelled request must reply promptly");
        assert_eq!(cancelled_got["ok"], false, "{cancelled_got}");
        assert_eq!(cancelled_got["stopped"], true, "{cancelled_got}");
        assert!(
            cancelled_got["error"].as_str().is_some_and(|e| e.contains("its file may still be written")),
            "cancel wording must note writes_file = true: {cancelled_got}"
        );
        assert!(h.app.control_job.is_none());
        assert!(Arc::ptr_eq(&before, &h.app.session.doc));
        assert!(h.app.session.doc.links.is_empty());
        drop(gate_tx);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn extract_component_drops_earlier_notices_undo_and_preserves_view_turn() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = false;
        let _plate = add_plate_component(&mut h.app.session);
        h.app.set_status("an earlier move", false);
        h.app.status_undo = true;
        let mut turn_to = h.app.cam;
        turn_to.yaw += 0.75;
        h.app.cam_anim = Some(solidcraft_viewport::CameraAnim::new(h.app.cam, turn_to, h.app.now));
        let file = h.dir.join("turn-plate.solidcraft");
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({"command": "component.extract", "params": {"component": "Plate", "path": file}}));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none());
        assert!(matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::ExtractComponent { .. })));

        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);
        let got = reply.try_recv().expect("extract answered");
        assert_eq!(got["ok"], true, "{got}");
        assert!(!h.app.status_undo, "earlier Undo notice must be dropped once extract lands: {:?}", h.app.status);
        assert!(!h.app.status.as_ref().is_some_and(|(text, ..)| text.contains("an earlier move")), "{:?}", h.app.status);
        assert!(h.app.cam_anim.is_some(), "in-progress view turn must not be cancelled when extract lands");
        assert!(h.app.pending_fit.is_none(), "extract must not schedule a refit");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn stopping_chat_turn_during_extract_cancels_worker_and_warns_about_file() {
        use std::sync::atomic::{AtomicBool, Ordering};

        // 1. Foreground chat turn stopped while extract is in flight.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let _plate = add_plate_component(&mut h.app.session);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let turn = Arc::new(AtomicBool::new(true));
        let file = h.dir.join("chat-fg-stop.solidcraft");
        let (mut req, reply) =
            ControlRequest::new("engine.execute", json!({"command": "component.extract", "params": {"component": "Plate", "path": file}}));
        req.chat_turn = Some(Arc::clone(&turn));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::Chat).is_none());
        let progress = match h.app.chat_jobs.job.as_ref().map(|j| &j.work) {
            Some(Work::ExtractComponent { progress, .. }) => Arc::clone(progress),
            _ => panic!("expected foreground ExtractComponent chat job"),
        };
        turn.store(false, Ordering::Relaxed);
        h.app.poll_control_jobs(&h.ctx);
        assert!(h.app.chat_jobs.job.is_none());
        assert!(progress.is_cancelled(), "stopping chat turn must cancel extract worker progress");
        let got = reply.try_recv().expect("stopped chat extract must reply");
        assert_eq!(got["ok"], false, "{got}");
        assert_eq!(got["stopped"], true, "{got}");
        let err = got["error"].as_str().unwrap_or_default();
        assert!(!err.starts_with("not run:"), "started extract must not claim not run: {got}");
        assert!(err.contains("its file may still be written"), "{got}");
        drop(gate_tx);

        // 2. Background tab chat turn stopped while extract is in flight.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = None;
        let _plate = add_plate_component(&mut h.app.session);
        let bg_doc = h.app.session.document_id.clone();
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let turn = Arc::new(AtomicBool::new(true));
        let file = h.dir.join("chat-bg-stop.solidcraft");
        let (mut req, reply) = ControlRequest::new(
            "engine.execute",
            json!({"document": bg_doc, "command": "component.extract", "params": {"component": "Plate", "path": file}}),
        );
        req.chat_turn = Some(Arc::clone(&turn));
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        tx.send(req).unwrap();
        h.app.drain_control(&h.ctx);
        let progress = match h.app.docs.slot(0).and_then(|s| s.jobs.chat_jobs.job.as_ref()).map(|j| &j.work) {
            Some(Work::ExtractComponent { progress, .. }) => Arc::clone(progress),
            _ => panic!("expected background ExtractComponent chat job"),
        };
        turn.store(false, Ordering::Relaxed);
        h.app.poll_control_jobs(&h.ctx);
        assert!(h.app.docs.slot(0).unwrap().jobs.chat_jobs.job.is_none());
        assert!(progress.is_cancelled(), "stopping background chat turn must cancel extract worker progress");
        let got = reply.try_recv().expect("stopped background chat extract must reply");
        assert_eq!(got["ok"], false, "{got}");
        assert_eq!(got["stopped"], true, "{got}");
        let err = got["error"].as_str().unwrap_or_default();
        assert!(!err.starts_with("not run:"), "started background extract must not claim not run: {got}");
        assert!(err.contains("its file may still be written"), "{got}");
        drop(gate_tx);

        // 3. Closing the tab for a started chat extract cancels progress and warns about the file.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let _plate = add_plate_component(&mut h.app.session);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let turn = Arc::new(AtomicBool::new(true));
        let file = h.dir.join("chat-close-stop.solidcraft");
        let (mut req, reply) =
            ControlRequest::new("engine.execute", json!({"command": "component.extract", "params": {"component": "Plate", "path": file}}));
        req.chat_turn = Some(Arc::clone(&turn));
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::Chat).is_none());
        let job = h.app.chat_jobs.job.take().expect("started extract job");
        let progress = match &job.work {
            Work::ExtractComponent { progress, .. } => Arc::clone(progress),
            _ => panic!("expected ExtractComponent"),
        };
        job.cancel_for_close();
        assert!(progress.is_cancelled());
        let got = reply.try_recv().expect("cancel_for_close must reply");
        let err = got["error"].as_str().unwrap_or_default();
        assert!(!err.starts_with("not run:"), "{got}");
        assert!(err.contains("its file may still be written"), "{got}");
        drop(gate_tx);
    }

    /// A 10 x 20 x 30 mm box scanned without its top, imported as the mesh body Scan.
    fn open_scan() -> crate::scenario::Harness {
        use solidcraft_engine::doc::{Document, FeatureKind, MeshData};
        let corners = [[0., 0., 0.], [10., 0., 0.], [10., 20., 0.], [0., 20., 0.], [0., 0., 30.], [10., 0., 30.], [10., 20., 30.], [0., 20., 30.]];
        let triangles = vec![0, 2, 1, 0, 3, 2, 0, 1, 5, 0, 5, 4, 1, 2, 6, 1, 6, 5, 2, 3, 7, 2, 7, 6, 3, 0, 4, 3, 4, 7];
        let mesh = MeshData {
            name: "Scan".into(),
            positions: corners.as_flattened().to_vec().into(),
            triangles: triangles.into(),
            color: None,
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
        };
        let mut doc = Document::default();
        doc.add_feature(FeatureKind::MeshImport { file: "scan.stl".into(), meshes: vec![mesh] }, Some("Imported mesh")).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.session = solidcraft_engine::Session::new(doc);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        h
    }

    /// An agent's `mesh.check` repairs the mesh to say what that comes to, seconds on a large scan.
    /// It ran ahead on a copy, then again on the window thread, which held the window and its Stop.
    /// Sent alone or first in a batch it is answered from the copy; after a design change it runs
    /// ahead with the change, and the window finds the report kept.
    #[test]
    fn a_mesh_check_is_repaired_beside_the_window() {
        let here = open_scan().app.run("mesh.check", json!({"body": "Scan"})).unwrap();
        assert_eq!((&here["repair"]["holes_filled"], &here["repair"]["closed"]), (&json!(1), &json!(true)), "{here}");
        let check = json!({"command": "mesh.check", "params": {"body": "Scan"}});

        let mut h = open_scan();
        let (req, reply) = ControlRequest::new("engine.execute", check.clone());
        assert!(copy_read_for(&h.app.session, &req).is_some(), "read on a copy");
        assert!(req.ticket.take());
        assert!(h.app.offload_control_into(&h.ctx, req, JobTarget::App).is_none(), "it leaves the window thread");
        let mut alone = None;
        for _ in 0..3000 {
            h.app.poll_control_jobs(&h.ctx);
            alone = reply.try_recv().ok();
            if alone.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(alone.expect("answered")["result"], here);

        let change = json!({"command": "solid.box", "params": {"corner": [50, 0, 0], "length": 5, "width": 5, "height": 5, "operation": "new_body"}});
        for (steps, at) in [([check.clone(), change.clone()], 0), ([change, check], 1)] {
            let mut h = open_scan();
            let request = json!({"commands": steps});
            assert_eq!(reads_ahead("engine.batch", &request).len(), 1 - at, "answered from the copy when it comes first");
            let (left, reply) = offload(&mut h, &request);
            assert!(left.is_none(), "step {at}: the batch leaves the window thread");
            worker_done(&mut h.app);
            assert!(h.app.session.has_mesh_check("Scan"), "step {at}: repaired before the window runs the batch");
            h.app.poll_control_jobs(&h.ctx);
            let beside = reply.try_recv().expect("answered once its evaluation is in");
            assert_eq!(beside["result"]["completed"], 2, "{beside}");
            assert_eq!(untimed(&beside["result"]["results"][at]), here, "step {at}");
        }
    }

    /// Build a saved assembly under `dir/asm/main.sc` that links `dir/parts/block.sc` via a
    /// relative path, returning `(asm_path, linked_component_id)`.
    #[cfg(not(target_arch = "wasm32"))]
    fn save_relative_linked_assembly(dir: &std::path::Path) -> (std::path::PathBuf, u64) {
        let parts_dir = dir.join("parts");
        let asm_dir = dir.join("asm");
        std::fs::create_dir_all(&parts_dir).unwrap();
        std::fs::create_dir_all(&asm_dir).unwrap();
        let part_path = parts_dir.join("block.sc");
        let asm_path = asm_dir.join("main.sc");

        let mut part = solidcraft_engine_app::session();
        part.execute("solid.box", &json!({"body_name": "Block", "length": 20, "width": 14, "height": 8})).unwrap();
        part.execute("solid.cylinder", &json!({"base": [10, 7, -1], "axis": [0, 0, 1], "radius": 3, "height": 10, "operation": "cut"})).unwrap();
        part.execute("file.save", &json!({"path": part_path})).unwrap();

        let mut asm = solidcraft_engine_app::session();
        asm.execute("solid.box", &json!({"body_name": "Base", "length": 40, "width": 40, "height": 4})).unwrap();
        asm.execute("file.save_as", &json!({"path": asm_path})).unwrap();
        let inserted = asm.execute("component.insert_design", &json!({"path": part_path, "name": "LinkedPart", "translate": [5, 5, 4]})).unwrap();
        let comp = inserted["component"].as_u64().expect("inserted component id");
        asm.execute("file.save", &json!({})).unwrap();
        let saved_doc = solidcraft_engine::io::read_design(&std::fs::read(&asm_path).unwrap()).unwrap();
        let stored_link = &saved_doc.links.get(&comp).expect("link recorded").path;
        assert!(!std::path::Path::new(stored_link).is_absolute(), "link path must be relative: {stored_link}");
        (asm_path, comp)
    }

    #[test]
    fn break_link_is_not_computed_ahead_and_runs_on_a_copy_in_a_dry_run() {
        let params = json!({"component": 2});
        assert!(!computes_ahead("component.break_link", &params));
        assert!(runs_on_a_copy("component.break_link", &params));
    }

    /// #35347: `component.break_link` with a relative linked `.sc` file executes whole on a worker
    /// with `session.path` preserved, lands via `accept_commands` with zero feature recomputation on
    /// the window thread, preserves geometry, imported history, dirty state and undo, and matches a
    /// synchronous window run.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn break_link_runs_off_thread_with_relative_link_and_matches_window_run() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let (asm_path, comp) = save_relative_linked_assembly(&h.dir);
        h.app.run("doc.open", json!({"path": asm_path})).unwrap();
        h.app.session.settle_feature_checks(true);
        assert!(!h.app.session.provisional);
        assert!(!h.app.session.is_dirty());
        assert_eq!(h.app.session.doc.links.len(), 1);
        let original_doc = h.app.session.doc.clone();
        let original_bodies = h.app.session.world_state().unwrap().bodies.len();
        let original_gen = h.app.session.doc_revision();
        let original_undo = h.app.session.undo.len();
        let worker_recomputed_before = h.app.session.model.recomputed;

        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let request = json!({"command": "component.break_link", "params": {"component": comp}});
        let (req, reply) = ControlRequest::new("engine.execute", request.clone());
        assert!(req.ticket.take());
        let left = h.app.offload_control_into(&h.ctx, req, JobTarget::App);
        assert!(left.is_none(), "component.break_link leaves the window thread");
        assert!(
            matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::BreakLink { .. })),
            "uses dedicated Work::BreakLink worker, not Work::Ahead"
        );
        assert!(Arc::ptr_eq(&original_doc, &h.app.session.doc), "window doc stays untouched while worker runs");
        assert!(reply.try_recv().is_err());

        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);
        let accepted_recomputed = h.app.session.model.recomputed;

        let beside = reply.try_recv().expect("answered once worker completed");
        assert_eq!(beside["ok"], true, "{beside}");
        assert_eq!(beside["result"]["history"], true, "relative linked history brought in: {beside}");
        assert!(beside["result"]["features"].as_array().is_some_and(|f| f.len() >= 2), "imported box + cylinder history: {beside}");
        assert!(h.app.session.doc.links.is_empty(), "link removed");
        assert!(h.app.session.is_dirty(), "session marked dirty");
        assert!(h.app.session.doc_revision() > original_gen, "doc_generation incremented");
        assert_eq!(h.app.session.undo.len(), original_undo + 1, "one undo step recorded");
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), original_bodies, "geometry body count preserved");
        assert_eq!(h.app.session.model.recomputed, accepted_recomputed, "world_state reuses the worker's evaluated model");
        let off_thread_doc = h.app.session.doc.clone();
        let off_thread_undo_len = h.app.session.undo.len();

        // Undo restores the link and original document cleanly.
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.links.len(), 1, "undo restores the link");
        assert!(*h.app.session.doc == *original_doc, "undo restores original document");

        // Synchronous twin on the window thread produces the identical reply, document, and undo depth.
        let mut twin = crate::scenario::Harness::new();
        twin.app.home.open = false;
        twin.app.apply_off_thread = None;
        twin.app.run("doc.open", json!({"path": asm_path})).unwrap();
        twin.app.session.settle_feature_checks(true);
        let twin_recomputed_before = twin.app.session.model.recomputed;
        let (req, at_once) = ControlRequest::new("engine.execute", request);
        assert!(req.ticket.take());
        let req = twin.app.offload_control_into(&twin.ctx, req, JobTarget::App).expect("runs synchronously");
        twin.app.run_control(&twin.ctx, req);
        assert_eq!(
            accepted_recomputed - worker_recomputed_before,
            twin.app.session.model.recomputed - twin_recomputed_before,
            "features evaluated once on the worker, never re-evaluated on the window thread"
        );
        let here = at_once.try_recv().expect("answered synchronously");
        assert_eq!(untimed(&beside), untimed(&here));
        assert!(*off_thread_doc == *twin.app.session.doc, "off-thread doc matches synchronous run");
        assert_eq!(off_thread_undo_len, twin.app.session.undo.len(), "off-thread undo depth matches synchronous run");
    }

    /// Break Link for the design it names, or the one in front when it names none, computed while the
    /// person opens a file: it waits for the file and then runs in its own design, not in the one
    /// just opened (#42338).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn break_link_goes_back_to_its_design_after_a_file_opened() {
        for names_it in [true, false] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let (asm_path, comp) = save_relative_linked_assembly(&h.dir);
            let copy = asm_path.with_file_name("copy.sc");
            std::fs::copy(&asm_path, &copy).unwrap();
            h.app.run("doc.open", json!({"path": asm_path})).unwrap();
            h.app.session.settle_feature_checks(true);
            h.app.preferences.file_operations_wait = true;
            h.app.apply_off_thread = Some(std::time::Duration::ZERO);
            h.app.preferences.agent_off_thread = true;
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.control_rx = Some(rx);
            let mut request = json!({"command": "component.break_link", "params": {"component": comp}});
            if names_it {
                request["document"] = json!(h.app.session.document_id);
            }
            let (req, reply) = ControlRequest::new("engine.execute", request);
            tx.send(req).unwrap();
            h.frames(1);
            assert!(matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::BreakLink { .. })));
            crate::file_load::begin(&mut h.app, copy.to_str().unwrap(), false);
            worker_done(&mut h.app);
            h.app.poll_control_jobs(&h.ctx);
            assert_eq!(h.app.control_held.len(), 1, "computed, it waits for the file");
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let got = loop {
                h.frames(1);
                if let Ok(v) = reply.try_recv() {
                    break v;
                }
                assert!(std::time::Instant::now() < deadline, "no answer once the file is open");
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            assert_eq!(got["ok"], true, "{got}");
            let links = |path: &std::path::Path| {
                let sessions = crate::documents::open_sessions(&h.app);
                sessions
                    .into_iter()
                    .find(|s| s.path.as_deref().is_some_and(|p| p.ends_with(path.file_name().unwrap().to_str().unwrap())))
                    .unwrap()
                    .doc
                    .links
                    .len()
            };
            assert_eq!((links(&asm_path), links(&copy)), (0, 1), "names it {names_it}: only its own design lost the link: {got}");
        }
    }

    /// #35347: `component.break_link` targeting a background tab runs on a worker without switching
    /// tabs or blocking the foreground window, resolves its relative link against that tab's path,
    /// and preserves undo and history on the background tab.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn break_link_runs_off_thread_on_background_tab_with_relative_link() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let (asm_path, comp) = save_relative_linked_assembly(&h.dir);
        h.app.run("doc.open", json!({"path": asm_path})).unwrap();
        h.app.session.settle_feature_checks(true);
        let doc_a = h.app.session.document_id.clone();
        let before = h.app.session.design_revision();

        // Open Tab B and leave Tab A in the background.
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.sphere", json!({"diameter": 8})).unwrap();
        h.app.session.settle_feature_checks(true);
        let doc_b = h.app.session.document_id.clone();
        let doc_b_before = h.app.session.doc.clone();
        assert_ne!(doc_a, doc_b);

        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));

        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (req, reply) =
            ControlRequest::new("engine.execute", json!({"document": doc_a, "command": "component.break_link", "params": {"component": comp}}));
        tx.send(req).unwrap();
        h.frames(2);

        assert_eq!(h.app.session.document_id, doc_b, "foreground tab stayed on Tab B");
        assert!(reply.try_recv().is_err(), "worker is gated off-thread");
        let bg_job_is_break_link =
            h.app.docs.slot(0).and_then(|slot| slot.jobs.chat_jobs.job.as_ref()).is_some_and(|job| matches!(job.work, Work::BreakLink { .. }));
        assert!(bg_job_is_break_link, "background tab queued Work::BreakLink off-thread");

        h.app.apply_gate = None;
        let _ = gate_tx.send(());
        let got = frames_until(&mut h, &reply);
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(got["result"]["history"], true, "background relative linked history brought in: {got}");
        assert!(got["result"]["features"].as_array().is_some_and(|f| f.len() >= 2), "{got}");
        assert_eq!(h.app.session.document_id, doc_b, "foreground tab remained Tab B");
        assert!(Arc::ptr_eq(&doc_b_before, &h.app.session.doc), "foreground Tab B untouched");

        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, doc_a);
        assert!(h.app.session.doc.links.is_empty(), "background tab link broken");
        assert!(h.app.session.is_dirty(), "background tab marked dirty");
        assert_eq!(h.app.session.undo.len(), 1, "background tab undo recorded");
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.links.len(), 1, "background tab undo restores link");
        // #41617: the reply says which design it ran on and which it left.
        assert_eq!(got["revisions"]["before"], before, "{got}");
        assert!(got["revisions"]["after"].as_u64().is_some_and(|after| after != before), "{got}");
    }

    /// #35347: a concurrent user edit while `Work::BreakLink` computes on the worker must never be
    /// overwritten; the stale worker result is discarded and retried against the updated session so
    /// both edits and their undo steps remain intact.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn break_link_concurrent_edit_retries_without_corrupting_session() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let (asm_path, comp) = save_relative_linked_assembly(&h.dir);
        h.app.run("doc.open", json!({"path": asm_path})).unwrap();
        h.app.session.settle_feature_checks(true);

        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));

        let (req, reply) = ControlRequest::new("engine.execute", json!({"command": "component.break_link", "params": {"component": comp}}));
        assert!(req.ticket.take());
        let left = h.app.offload_control_into(&h.ctx, req, JobTarget::App);
        assert!(left.is_none());

        // User edits the design while the worker is still computing against the previous snapshot.
        h.app
            .run(
                "solid.box",
                json!({"body_name": "ConcurrentBox", "corner": [60, 0, 0], "length": 6, "width": 6, "height": 6, "operation": "new_body"}),
            )
            .unwrap();
        h.app.session.settle_feature_checks(true);
        assert!(h.app.session.world_state().unwrap().bodies.iter().any(|b| b.name == "ConcurrentBox"));

        // Release the first (now stale) worker; remove gate so the retry completes freely.
        h.app.apply_gate = None;
        let _ = gate_tx.send(());
        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);

        // Stale result must not be applied; a retry job (`tries == 1`) is queued instead.
        assert!(reply.try_recv().is_err(), "stale worker result must not reply");
        assert!(
            matches!(h.app.control_job.as_ref().map(|j| &j.work), Some(Work::BreakLink { tries: 1, .. })),
            "retried BreakLink on the updated session"
        );
        assert!(h.app.session.world_state().unwrap().bodies.iter().any(|b| b.name == "ConcurrentBox"));
        assert_eq!(h.app.session.doc.links.len(), 1, "link not broken until retry lands");

        worker_done(&mut h.app);
        h.app.poll_control_jobs(&h.ctx);
        let got = reply.try_recv().expect("retry answered");
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(got["result"]["history"], true, "{got}");
        assert!(h.app.session.doc.links.is_empty(), "link broken after retry");
        let bodies: Vec<String> = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
        assert!(bodies.iter().any(|b| b == "ConcurrentBox"), "concurrent edit preserved: {bodies:?}");
        assert!(bodies.iter().any(|b| b == "Base"), "base body preserved: {bodies:?}");
        assert_eq!(h.app.session.undo.len(), 2, "both concurrent edit and Break Link are separate undo steps");

        // Undoing Break Link restores the link while keeping the concurrent edit.
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.links.len(), 1);
        assert!(h.app.session.world_state().unwrap().bodies.iter().any(|b| b.name == "ConcurrentBox"));
    }

    fn sketch_edit_design_on_background_tab(beside: bool) -> (crate::scenario::Harness, u64) {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for (command, params) in [
            ("solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 60, "height": 10, "body_name": "Base"})),
            ("sketch.create", json!({"plane": "XY", "name": "Profile"})),
            (
                "sketch.line",
                json!({"points": [[10, 10], [40, 10], [40, 40], [10, 40]], "closed": true, "ids": ["s1", "s2", "s3", "s4"], "infer": false}),
            ),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Profile", "distance": 15, "operation": "new_body", "body_name": "Boss"})),
            ("solid.box", json!({"corner": [100, 0, 0], "length": 12, "width": 12, "height": 12, "operation": "new_body", "body_name": "Keep"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        h.app.session.settle_feature_checks(true);
        h.app.apply_off_thread = beside.then_some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = beside;
        let bg_tab = h.app.docs.current_tab();
        crate::documents::new_tab(&mut h.app);
        h.app.run("solid.sphere", json!({"diameter": 10})).unwrap();
        h.app.session.settle_feature_checks(true);
        (h, bg_tab)
    }

    fn sketch_edit_batch_payload() -> Value {
        json!({
            "commands": [
                {"command": "sketch.edit", "params": {"sketch": "Profile"}},
                {"command": "sketch.delete", "params": {"entities": ["s1", "s2", "s3", "s4"]}},
                {"command": "sketch.line", "params": {"points": [[10, 10], [55, 10], [55, 45], [10, 45]], "closed": true, "ids": ["n1", "n2", "n3", "n4"], "infer": false}},
                {"command": "sketch.fillet", "params": {"point": "n1.end", "radius": 4}},
                {"command": "sketch.finish", "params": {}}
            ]
        })
    }

    fn finish_slot_worker_for_test(app: &mut SolveApp, tab_id: u64) {
        let job = app.docs.slot_for_tab_mut(tab_id).and_then(|s| s.jobs.chat_jobs.job.as_mut()).expect("background batch job queued");
        let res = job.done.recv().expect("worker finished");
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(res).unwrap();
        job.done = done;
    }

    /// Red-check guard + synchronous parity: a background-tab `engine.batch` containing
    /// `sketch.edit -> sketch.delete -> sketch.line -> sketch.fillet -> sketch.finish` runs via
    /// `Work::BackgroundSketchBatch` off-window, leaves window evaluations at zero on adoption,
    /// produces the identical reply/document/selection, and records a single "Edit Sketch" undo step.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_edit_batch_computes_off_window_with_single_undo() {
        let request = sketch_edit_batch_payload();
        let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
        let original_doc = h.app.docs.slot_for_tab(bg_tab).unwrap().session.doc.clone();
        let evals_before = h.app.docs.slot_for_tab(bg_tab).unwrap().session.evaluation_count();
        let undo_before = h.app.docs.slot_for_tab(bg_tab).unwrap().session.undo.len();

        let (req, reply) = ControlRequest::new("engine.batch", request.clone());
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        h.app.drain_background_chat_jobs(&h.ctx);

        let queued = h
            .app
            .docs
            .slot_for_tab(bg_tab)
            .and_then(|s| s.jobs.chat_jobs.job.as_ref())
            .is_some_and(|j| matches!(j.work, Work::BackgroundSketchBatch { .. }));
        assert!(queued, "sketch.edit .. sketch.finish batch offloads as Work::BackgroundSketchBatch");
        assert!(Arc::ptr_eq(&h.app.docs.slot_for_tab(bg_tab).unwrap().session.doc, &original_doc));
        assert!(reply.try_recv().is_err());

        finish_slot_worker_for_test(&mut h.app, bg_tab);
        h.app.poll_control_jobs(&h.ctx);

        let beside = reply.try_recv().expect("answered after adoption");
        assert_eq!(beside["ok"], true, "{beside}");
        assert_eq!(beside["result"]["completed"], 5, "{beside}");
        let slot_after = h.app.docs.slot_for_tab_mut(bg_tab).unwrap();
        assert_eq!(slot_after.session.evaluation_count(), evals_before, "adoption must not evaluate on window thread");
        assert_eq!(slot_after.session.active_sketch, None);
        assert_eq!(slot_after.session.doc.marker, None);
        assert_eq!(slot_after.session.undo.len(), undo_before + 1, "single folded undo step");
        assert_eq!(slot_after.session.undo.last().unwrap().label, "Edit Sketch");

        let off_doc = slot_after.session.doc.clone();
        let off_undo_len = slot_after.session.undo.len();

        // Single undo restores the pre-edit document completely.
        slot_after.session.execute("edit.undo", &json!({})).unwrap();
        assert!(*slot_after.session.doc == *original_doc, "single undo restores pre-edit design");

        // Synchronous twin produces the identical reply, document, and undo depth.
        let (mut twin, twin_tab) = sketch_edit_design_on_background_tab(false);
        let (req, sync_reply) = ControlRequest::new("engine.batch", request);
        twin.app.docs.slot_for_tab_mut(twin_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        twin.app.drain_background_chat_jobs(&twin.ctx);
        let here = sync_reply.try_recv().expect("synchronous reply");
        assert_eq!(untimed(&beside), untimed(&here));
        let twin_slot = twin.app.docs.slot_for_tab(twin_tab).unwrap();
        assert!(*off_doc == *twin_slot.session.doc, "off-window doc matches synchronous");
        assert_eq!(off_undo_len, twin_slot.session.undo.len(), "off-window undo matches synchronous");
    }

    /// A batch that draws a new sketch and extrudes it is computed off the window thread too, with
    /// the reply, the design and the undo steps it has when run there, whichever command finishes
    /// the sketch.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_create_batch_matches_the_window_thread() {
        for finish in ["sketch.finish", "sketch.finish_auto_constrain"] {
            sketch_create_batch_matches(finish);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn sketch_create_batch_matches(finish: &str) {
        let request = json!({
            "commands": [
                {"command": "sketch.create", "params": {"plane": "XY", "name": "Rib"}},
                {"command": "sketch.line", "params": {"points": [[50, 5], [60, 5], [60, 20], [50, 20]], "closed": true, "ids": ["r1", "r2", "r3", "r4"], "infer": false}},
                {"command": finish, "params": {}},
                {"command": "solid.extrude", "params": {"sketch": "Rib", "distance": 8, "operation": "new_body", "body_name": "RibBody"}}
            ]
        });
        let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
        let evals_before = h.app.docs.slot_for_tab(bg_tab).unwrap().session.evaluation_count();
        let (req, reply) = ControlRequest::new("engine.batch", request.clone());
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        h.app.drain_background_chat_jobs(&h.ctx);
        let job = h.app.docs.slot_for_tab(bg_tab).and_then(|s| s.jobs.chat_jobs.job.as_ref());
        assert!(job.is_some_and(|j| matches!(j.work, Work::BackgroundSketchBatch { .. })), "{finish}: a new sketch's batch is computed beside");
        finish_slot_worker_for_test(&mut h.app, bg_tab);
        h.app.poll_control_jobs(&h.ctx);
        let beside = reply.try_recv().expect("answered after adoption");
        assert_eq!(beside["ok"], true, "{finish}: {beside}");

        let (mut twin, twin_tab) = sketch_edit_design_on_background_tab(false);
        let (req, sync_reply) = ControlRequest::new("engine.batch", request);
        twin.app.docs.slot_for_tab_mut(twin_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        twin.app.drain_background_chat_jobs(&twin.ctx);
        let here = sync_reply.try_recv().expect("synchronous reply");
        assert_eq!(untimed(&beside), untimed(&here));
        let labels = |s: &solidcraft_engine::Session| s.undo.iter().map(|u| u.label.clone()).collect::<Vec<_>>();
        let (off, on) = (&h.app.docs.slot_for_tab(bg_tab).unwrap().session, &twin.app.docs.slot_for_tab(twin_tab).unwrap().session);
        assert_eq!(off.evaluation_count(), evals_before, "nothing is evaluated on the window thread");
        assert!(*off.doc == *on.doc, "same design as on the window thread");
        assert_eq!(labels(off), labels(on), "same undo steps as on the window thread");
    }

    /// The user's open sketch is never lost or clobbered:
    /// 1) Foreground tab has an active user sketch while background tab executes `sketch.edit .. sketch.finish`.
    /// 2) Target tab already has an open user sketch -> never offloaded as `Work::BackgroundSketchBatch`.
    /// 3) User switches to target tab and opens a sketch while the worker computes -> stale result marked stale.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_edit_batch_never_loses_users_open_sketch() {
        let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
        // Case 1: User opens a sketch in the active foreground tab.
        h.app.run("sketch.create", json!({"plane": "XY", "name": "UserFg"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [15, 0]], "infer": false})).unwrap();
        let fg_sketch = h.app.session.active_sketch.expect("foreground user sketch open");
        let fg_doc_before = h.app.session.doc.clone();

        let (req, reply) = ControlRequest::new("engine.batch", sketch_edit_batch_payload());
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        h.app.drain_background_chat_jobs(&h.ctx);
        finish_slot_worker_for_test(&mut h.app, bg_tab);
        h.app.poll_control_jobs(&h.ctx);

        let got = reply.try_recv().expect("background batch finished");
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(h.app.session.active_sketch, Some(fg_sketch), "foreground open sketch preserved");
        assert!(Arc::ptr_eq(&h.app.session.doc, &fg_doc_before), "foreground doc preserved");

        // Case 2: Target background tab itself already has an open sketch -> never offloaded to BackgroundSketchBatch.
        assert!(crate::documents::select_tab(&mut h.app, bg_tab));
        h.app.run("sketch.create", json!({"plane": "XY", "name": "UserBg"})).unwrap();
        let opened_bg = h.app.session.active_sketch.unwrap();
        assert!(
            background_sketch_batch_request(&h.app.session, false, &ControlRequest::new("engine.batch", sketch_edit_batch_payload()).0).is_none()
        );
        assert_eq!(h.app.session.active_sketch, Some(opened_bg));
        h.app.run("sketch.cancel", json!({})).unwrap();

        // Case 3: Tab switched to foreground and user opens a sketch while worker computes under gate -> stale worker detected.
        let tab1 = h.app.docs.slot(1).unwrap().tab;
        assert!(crate::documents::select_tab(&mut h.app, tab1));
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let (req2, _reply2) = ControlRequest::new("engine.batch", sketch_edit_batch_payload());
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req2);
        h.app.drain_background_chat_jobs(&h.ctx);
        assert!(crate::documents::select_tab(&mut h.app, bg_tab));
        assert!(matches!(h.app.chat_jobs.job.as_ref().map(|j| &j.work), Some(Work::BackgroundSketchBatch { .. })));

        h.app.run("sketch.create", json!({"plane": "XY", "name": "UserConcurrent"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [5, 5]], "infer": false})).unwrap();
        let evals_after_user = h.app.session.evaluation_count();
        h.app.apply_gate = None;
        let _ = gate_tx.send(());
        if let Some(job) = h.app.chat_jobs.job.as_mut() {
            let r = job.done.recv().unwrap();
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(r).unwrap();
            job.done = done;
        }
        let worker_res = match &h.app.chat_jobs.job.as_ref().unwrap().work {
            Work::BackgroundSketchBatch { prepared, doc, revision, undo_len, path, batch, .. } => {
                let res = prepared.try_recv();
                let stale = is_computed_batch_stale(&h.app.session, doc, *revision, *undo_len, path, batch.rollback, &res);
                assert!(stale, "concurrent user sketch marks worker result stale so it can never be accepted");
                res.ok()
            }
            _ => None,
        };
        assert!(worker_res.is_some());
        assert_eq!(h.app.session.evaluation_count(), evals_after_user);
    }

    /// Tab switched to foreground without editing adopts cleanly off-window; closing the tab
    /// while the worker runs stops it and replies cleanly without panicking.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_edit_batch_handles_tab_switch_and_close() {
        // Part A: Switched to foreground while worker computes -> adopts without re-evaluating.
        let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
        let evals_before = h.app.docs.slot_for_tab(bg_tab).unwrap().session.evaluation_count();
        let (req, reply) = ControlRequest::new("engine.batch", sketch_edit_batch_payload());
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        h.app.drain_background_chat_jobs(&h.ctx);
        assert!(crate::documents::select_tab(&mut h.app, bg_tab));
        assert!(matches!(h.app.chat_jobs.job.as_ref().map(|j| &j.work), Some(Work::BackgroundSketchBatch { .. })));

        let job = h.app.chat_jobs.job.as_mut().unwrap();
        let r = job.done.recv().unwrap();
        let (tx, done) = std::sync::mpsc::channel();
        tx.send(r).unwrap();
        job.done = done;
        h.app.poll_control_jobs(&h.ctx);

        let got = reply.try_recv().expect("foreground adoption answered");
        assert_eq!(got["ok"], true, "{got}");
        assert_eq!(got["result"]["completed"], 5, "{got}");
        assert_eq!(h.app.session.evaluation_count(), evals_before, "adopted on switched foreground tab without re-evaluating");

        // Part B: Tab closed while worker is gated in background -> cancelled reply, zero leak.
        let (mut h2, bg_tab2) = sketch_edit_design_on_background_tab(true);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h2.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let (req2, reply2) = ControlRequest::new("engine.batch", sketch_edit_batch_payload());
        h2.app.docs.slot_for_tab_mut(bg_tab2).unwrap().jobs.chat_jobs.held.push_back(req2);
        h2.app.drain_background_chat_jobs(&h2.ctx);
        let close_idx = (0..h2.app.docs.count()).find(|&i| h2.app.docs.slot(i).is_some_and(|s| s.tab == bg_tab2)).expect("tab index");
        crate::documents::close(&mut h2.app, close_idx, true);
        let _ = gate_tx.send(());
        let closed = reply2.try_recv().expect("tab close sent cancellation reply");
        assert_eq!(closed["ok"], false, "{closed}");
        assert!(closed["error"].as_str().is_some_and(|e| e.contains("closed")), "{closed}");
    }

    /// The explicit allow-lists for `Work::BackgroundSketchBatch` stay honest: every listed id is
    /// a real canonical registered command, strictly sorted with no duplicates, has no window-only
    /// or file-writing refusal, and any unknown or session-only command is refused by default.
    #[test]
    fn background_sketch_batch_allow_list_is_honest() {
        let session = solidcraft_engine_app::session();
        let registered: std::collections::BTreeSet<&str> = solidcraft_engine_app::command_specs().iter().map(|c| c.id).collect();
        for (name, list) in [
            ("BACKGROUND_SKETCH_BATCH_IN_SKETCH", BACKGROUND_SKETCH_BATCH_IN_SKETCH),
            ("BACKGROUND_SKETCH_BATCH_OUTSIDE_SKETCH", BACKGROUND_SKETCH_BATCH_OUTSIDE_SKETCH),
        ] {
            for pair in list.windows(2) {
                assert!(pair[0] < pair[1], "{name} must be strictly sorted with no duplicates: {:?} >= {:?}", pair[0], pair[1]);
            }
            for &id in list {
                assert!(registered.contains(id), "{name}: `{id}` is not a registered command");
                assert_eq!(solidcraft_engine::find_command(id).map(|s| s.id), Some(id), "{name}: `{id}` is not canonical");
                assert!(crate::control::background_only_refusal(id).is_none(), "{name}: `{id}` requires the foreground tab");
                assert_ne!(
                    solidcraft_engine::control_pending::command_effect(id, &json!({})),
                    solidcraft_control::Effect::WritesFile,
                    "{name}: `{id}` writes a file"
                );
                assert!(
                    !id.starts_with("file.")
                        && !id.starts_with("view.")
                        && !id.starts_with("edit.")
                        && !id.starts_with("drawing.")
                        && !id.starts_with("plugin.")
                        && !id.starts_with("library.")
                        && !id.starts_with("render.")
                        && !id.starts_with("form.")
                        && !id.starts_with("motion."),
                    "{name}: `{id}` belongs to an excluded namespace"
                );
            }
        }
        // Any future/unknown command is refused by default, both inside and outside the open sketch.
        let unknown_in = vec![
            json!({"command": "sketch.create", "params": {"plane": "XY"}}),
            json!({"command": "future.sketch_op", "params": {}}),
            json!({"command": "sketch.finish", "params": {}}),
        ];
        assert!(!batch_finishes_a_sketch_for_worker(&session, &unknown_in));
        let unknown_out = vec![
            json!({"command": "sketch.create", "params": {"plane": "XY"}}),
            json!({"command": "sketch.finish", "params": {}}),
            json!({"command": "future.command", "params": {}}),
        ];
        assert!(!batch_finishes_a_sketch_for_worker(&session, &unknown_out));

        // Session-only, clipboard, analysis, and history-reading commands stay off the worker.
        for cmd in ["sketch.auto_project", "sketch.copy", "sketch.cut", "sketch.paste", "sketch.cancel", "sketch.snap.next", "sketch.snap.previous"] {
            let steps = vec![
                json!({"command": "sketch.create", "params": {"plane": "XY"}}),
                json!({"command": cmd, "params": {}}),
                json!({"command": "sketch.finish", "params": {}}),
            ];
            assert!(!batch_finishes_a_sketch_for_worker(&session, &steps), "in-sketch `{cmd}` must not offload");
        }
        for cmd in [
            "sketch.auto_project",
            "sketch.copy",
            "sketch.cut",
            "sketch.paste",
            "timeline.copy",
            "timeline.paste",
            "appearance.copy",
            "appearance.paste",
            "appearance.favorite",
            "appearance.identification_color",
            "component.cycle_color",
            "browser.swap_visibility",
            "inspect.section",
            "inspect.section.save",
            "inspect.colored_components",
            "inspect.surface_types",
            "inspect.zebra",
            "inspect.draft",
            "inspect.curvature_map",
            "inspect.curvature_comb",
            "inspect.isocurve",
            "inspect.interference",
            "document.inspect",
            "document.revision",
            "select.mode",
            "select.filter",
            "material.create",
            "library.entry.favorite",
        ] {
            let steps = vec![
                json!({"command": "sketch.create", "params": {"plane": "XY"}}),
                json!({"command": "sketch.finish", "params": {}}),
                json!({"command": cmd, "params": {}}),
            ];
            assert!(!batch_finishes_a_sketch_for_worker(&session, &steps), "outside-sketch `{cmd}` must not offload");
        }

        // Batches exceeding MAX_BACKGROUND_SKETCH_BATCH_STEPS stay on the existing path.
        let mut oversized = vec![json!({"command": "sketch.create", "params": {"plane": "XY"}})];
        for i in 0..MAX_BACKGROUND_SKETCH_BATCH_STEPS {
            oversized.push(json!({"command": "sketch.point", "params": {"x": i, "y": 0}}));
        }
        oversized.push(json!({"command": "sketch.finish", "params": {}}));
        assert!(oversized.len() > MAX_BACKGROUND_SKETCH_BATCH_STEPS);
        let (req, _reply) = ControlRequest::new("engine.batch", json!({"commands": oversized}));
        assert!(background_sketch_batch_request(&session, false, &req).is_none());
    }

    /// Background sketch batches containing commands that keep state on the session (settings,
    /// clipboards, analyses, `document.inspect`, or an already-active section) keep that state
    /// for the next request instead of dropping it through a scratch copy (#40974).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_batch_keeps_session_only_steps_for_next_request() {
        let send_bg = |h: &mut crate::scenario::Harness, bg_tab: u64, method: &str, params: Value| -> Value {
            let (req, reply) = ControlRequest::new(method, params);
            h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
            for _ in 0..8 {
                h.app.drain_background_chat_jobs(&h.ctx);
                if let Some(job) = h.app.docs.slot_for_tab_mut(bg_tab).and_then(|s| s.jobs.chat_jobs.job.as_mut()) {
                    let res = job.done.recv().expect("worker finished");
                    let (tx, done) = std::sync::mpsc::channel();
                    tx.send(res).unwrap();
                    job.done = done;
                }
                h.app.poll_control_jobs(&h.ctx);
                if let Ok(got) = reply.try_recv() {
                    return got;
                }
            }
            panic!("background request `{method}` did not finish");
        };

        // 1) sketch.auto_project {"value": false} -> next request toggles from off -> true.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SAuto"}},
                    {"command": "sketch.auto_project", "params": {"value": false}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let next = send_bg(&mut h, bg_tab, "engine.execute", json!({"command": "sketch.auto_project", "params": {}}));
            assert_eq!(next["ok"], true, "{next}");
            assert_eq!(next["result"]["auto_project"], true, "auto_project was turned off in the batch, so toggling turns it back on: {next}");
        }

        // 2) sketch.copy -> next request sketch.paste pastes.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SCopy"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "ids": ["c1"], "infer": false}},
                    {"command": "sketch.copy", "params": {"entities": ["c1"]}},
                    {"command": "sketch.finish", "params": {}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let next = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.edit", "params": {"sketch": "SCopy"}},
                    {"command": "sketch.paste", "params": {"translate": [20, 0]}},
                    {"command": "sketch.finish", "params": {}},
                ]}),
            );
            assert_eq!(next["ok"], true, "{next}");
            assert!(next["result"]["failed"].is_null(), "sketch.paste must find what sketch.copy stored: {next}");
        }

        // 3) sketch.cut -> next request sketch.paste pastes.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SCut"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "ids": ["k1"], "infer": false}},
                    {"command": "sketch.cut", "params": {"entities": ["k1"]}},
                    {"command": "sketch.finish", "params": {}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let next = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.edit", "params": {"sketch": "SCut"}},
                    {"command": "sketch.paste", "params": {"translate": [20, 0]}},
                    {"command": "sketch.finish", "params": {}},
                ]}),
            );
            assert_eq!(next["ok"], true, "{next}");
            assert!(next["result"]["failed"].is_null(), "sketch.paste must find what sketch.cut stored: {next}");
        }

        // 4) timeline.copy -> next request timeline.paste pastes.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "STl"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                    {"command": "timeline.copy", "params": {"features": ["Profile"]}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let next = send_bg(&mut h, bg_tab, "engine.execute", json!({"command": "timeline.paste", "params": {}}));
            assert_eq!(next["ok"], true, "timeline.paste must find what timeline.copy stored: {next}");
        }

        // 5) appearance.copy -> next request appearance.paste pastes.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let assign = send_bg(
                &mut h,
                bg_tab,
                "engine.execute",
                json!({"command": "appearance.assign", "params": {"bodies": ["Base"], "color": "#cc3333"}}),
            );
            assert_eq!(assign["ok"], true, "{assign}");
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SApp"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                    {"command": "appearance.copy", "params": {"target": {"body": "Base"}}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let next = send_bg(&mut h, bg_tab, "engine.execute", json!({"command": "appearance.paste", "params": {"bodies": ["Keep"]}}));
            assert_eq!(next["ok"], true, "appearance.paste must find what appearance.copy stored: {next}");
        }

        // 6) inspect.section -> next request inspect.section.save saves it;
        //    and an already-active section is known to a subsequent sketch batch.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SSec"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                    {"command": "inspect.section", "params": {"plane": "XY", "offset": 5}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let saved = send_bg(&mut h, bg_tab, "engine.execute", json!({"command": "inspect.section.save", "params": {"name": "Cut1"}}));
            assert_eq!(saved["ok"], true, "inspect.section.save must see the section created by the batch: {saved}");

            // Already-active section must stay visible to a following sketch batch (takes_computed_context is false).
            let slot_session = &h.app.docs.slot_for_tab(bg_tab).unwrap().session;
            assert!(!slot_session.takes_computed_context(), "active section must keep batches off the scratch worker");
            let saved_in_batch = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SSec2"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                    {"command": "inspect.section.save", "params": {"name": "Cut2"}},
                ]}),
            );
            assert_eq!(saved_in_batch["ok"], true, "{saved_in_batch}");
            assert!(saved_in_batch["result"]["failed"].is_null(), "existing section must stay visible inside batch: {saved_in_batch}");
        }

        // 7) inspect.colored_components, inspect.surface_types, and document.inspect.
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let live_undo_before = h.app.docs.slot_for_tab(bg_tab).unwrap().session.undo.len();
            assert!(live_undo_before > 0);
            let got = send_bg(
                &mut h,
                bg_tab,
                "engine.batch",
                json!({"commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "SInsp"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                    {"command": "inspect.colored_components", "params": {"enabled": true}},
                    {"command": "inspect.surface_types", "params": {"enabled": true}},
                    {"command": "document.inspect", "params": {}},
                ]}),
            );
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let inspect_res = &got["result"]["results"][5];
            assert!(
                inspect_res["undo"].as_u64().is_some_and(|u| u as usize >= live_undo_before),
                "document.inspect in batch must see live undo depth (>= {live_undo_before}), got {inspect_res}"
            );
            let toggle_cc = send_bg(&mut h, bg_tab, "engine.execute", json!({"command": "inspect.colored_components", "params": {}}));
            assert_eq!(toggle_cc["result"]["enabled"], false, "colored_components was on after batch, so toggling turns it off: {toggle_cc}");
            let toggle_st = send_bg(&mut h, bg_tab, "engine.execute", json!({"command": "inspect.surface_types", "params": {}}));
            assert_eq!(toggle_st["result"]["enabled"], false, "surface_types was on after batch, so toggling turns it off: {toggle_st}");
        }
    }

    /// When a tab is shown while its `Work::BackgroundSketchBatch` computes, finishing reports the
    /// operation outcome to `ui.operations` (`done` on success, `failed` on a failing step) and
    /// never appends an extra `"Batch done"` line to the design's log.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_batch_foreground_records_operation_and_skips_batch_done_echo() {
        let batch_done_line = |h: &crate::scenario::Harness| {
            let language = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
            let label = crate::agent_label::name_in(language, "engine.batch");
            crate::tr!(language, "ui.command_done", command = label.as_str())
        };

        // Case A: Successful batch shown while computing -> ui.operations finished: done, no "Batch done".
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let (gate_tx, gate_rx) = std::sync::mpsc::channel();
            h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
            let (req, reply) = ControlRequest::new("engine.batch", sketch_edit_batch_payload());
            h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
            h.app.drain_background_chat_jobs(&h.ctx);
            assert!(crate::documents::select_tab(&mut h.app, bg_tab));
            assert!(matches!(h.app.chat_jobs.job.as_ref().map(|j| &j.work), Some(Work::BackgroundSketchBatch { .. })));
            // Seeing the operation under way registers its row label for `operations::ended`.
            let running = crate::operations::control(&mut h.app, &json!({})).unwrap();
            assert!(running["operations"].as_array().unwrap().iter().any(|r| r["key"] == "agent"), "{running}");
            h.app.apply_gate = None;
            let _ = gate_tx.send(());
            let job = h.app.chat_jobs.job.as_mut().unwrap();
            let r = job.done.recv().unwrap();
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(r).unwrap();
            job.done = done;
            h.app.poll_control_jobs(&h.ctx);

            let got = reply.try_recv().expect("foreground batch answered");
            assert_eq!(got["ok"], true, "{got}");
            assert!(got["result"]["failed"].is_null(), "{got}");
            let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
            let ended = listed["finished"].as_array().unwrap().iter().find(|f| f["key"] == "agent").expect("agent listed in finished");
            assert_eq!(ended["outcome"], "done", "{ended}");
            let unwanted = batch_done_line(&h);
            assert!(!h.app.session.log.iter().any(|line| line == &unwanted), "unexpected `{unwanted}` in log: {:?}", h.app.session.log);
        }

        // Case B: Failing step with rollback shown while computing -> ui.operations finished: failed, no "Batch done".
        {
            let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
            let (gate_tx, gate_rx) = std::sync::mpsc::channel();
            h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
            let failing_payload = json!({
                "commands": [
                    {"command": "sketch.create", "params": {"plane": "XY", "name": "WillFail"}},
                    {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                    {"command": "sketch.finish", "params": {}},
                    {"command": "solid.extrude", "params": {"sketch": "NoSuchSketch", "distance": 10}}
                ]
            });
            let (req, reply) = ControlRequest::new("engine.batch", failing_payload);
            h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
            h.app.drain_background_chat_jobs(&h.ctx);
            assert!(crate::documents::select_tab(&mut h.app, bg_tab));
            assert!(matches!(h.app.chat_jobs.job.as_ref().map(|j| &j.work), Some(Work::BackgroundSketchBatch { .. })));
            let running = crate::operations::control(&mut h.app, &json!({})).unwrap();
            assert!(running["operations"].as_array().unwrap().iter().any(|r| r["key"] == "agent"), "{running}");
            h.app.apply_gate = None;
            let _ = gate_tx.send(());
            let job = h.app.chat_jobs.job.as_mut().unwrap();
            let r = job.done.recv().unwrap();
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(r).unwrap();
            job.done = done;
            h.app.poll_control_jobs(&h.ctx);

            let got = reply.try_recv().expect("foreground failed batch answered");
            assert_eq!(got["ok"], true, "{got}");
            assert_eq!(got["result"]["rolled_back"], true, "{got}");
            let listed = crate::operations::control(&mut h.app, &json!({})).unwrap();
            let ended = listed["finished"].as_array().unwrap().iter().find(|f| f["key"] == "agent").expect("agent listed in finished");
            assert_eq!(ended["outcome"], "failed", "{ended}");
            let unwanted = batch_done_line(&h);
            assert!(
                !h.app.session.log.iter().any(|line| line == &unwanted),
                "unexpected `{unwanted}` in log after rollback: {:?}",
                h.app.session.log
            );
        }
    }

    /// Quitting while a `Work::BackgroundSketchBatch` is running on a background tab cancels its
    /// worker progress and replies with `closing()`.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_batch_quitting_cancels_worker_and_answers_closing() {
        let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
        let (gate_tx, gate_rx) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(Arc::new(std::sync::Mutex::new(gate_rx)));
        let (req, reply) = ControlRequest::new("engine.batch", sketch_edit_batch_payload());
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        h.app.drain_background_chat_jobs(&h.ctx);
        let progress = match &h.app.docs.slot_for_tab(bg_tab).unwrap().jobs.chat_jobs.job.as_ref().unwrap().work {
            Work::BackgroundSketchBatch { progress, .. } => progress.clone(),
            _ => panic!("expected Work::BackgroundSketchBatch"),
        };
        assert!(!progress.is_cancelled());
        h.app.quit_requested = true;
        h.app.docs.quit_chosen = true;
        h.app.poll_control_jobs(&h.ctx);
        let _ = gate_tx.send(());
        assert!(progress.is_cancelled(), "worker progress must be cancelled when quitting");
        let got = reply.try_recv().expect("closing reply sent");
        assert_eq!(got, closing(), "{got}");
    }

    /// A background sketch batch that assigns a library material keeps the entry in
    /// `preferences.library_recent` on adoption, and leaves `library_recent` untouched on rollback.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn background_sketch_batch_keeps_library_picks_on_adoption_only() {
        let (mut h, bg_tab) = sketch_edit_design_on_background_tab(true);
        crate::library_places::sync(&mut h.app, &h.ctx);
        let listed = h.app.session.execute("library.entry.list", &json!({"library": "solidcraft.builtin"})).unwrap();
        let entry = listed["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|e| e["kind"] == "material")
            .and_then(|e| e["id"].as_str())
            .expect("at least one built-in material entry")
            .to_string();
        h.app.preferences.library_recent.clear();

        // Rolled-back batch must NOT add the entry to library_recent.
        let (req_fail, reply_fail) = ControlRequest::new(
            "engine.batch",
            json!({"commands": [
                {"command": "sketch.create", "params": {"plane": "XY", "name": "SMatFail"}},
                {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                {"command": "sketch.finish", "params": {}},
                {"command": "material.assign", "params": {"bodies": ["Base"], "entry": entry}},
                {"command": "solid.extrude", "params": {"sketch": "NoSuchSketch", "distance": 10}},
            ]}),
        );
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req_fail);
        h.app.drain_background_chat_jobs(&h.ctx);
        finish_slot_worker_for_test(&mut h.app, bg_tab);
        h.app.poll_control_jobs(&h.ctx);
        let got_fail = reply_fail.try_recv().expect("failed batch answered");
        assert_eq!(got_fail["result"]["rolled_back"], true, "{got_fail}");
        assert!(h.app.preferences.library_recent.is_empty(), "rolled-back batch must not keep library_recent");

        // A dry run's batch stays in the design for its client to read, but not in library_recent.
        let (req_dry, reply_dry) = ControlRequest::new(
            "engine.batch",
            json!({"dry_run": true, "commands": [
                {"command": "sketch.create", "params": {"plane": "XY", "name": "SMatDry"}},
                {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                {"command": "sketch.finish", "params": {}},
                {"command": "material.assign", "params": {"bodies": ["Base"], "entry": entry}},
            ]}),
        );
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req_dry);
        h.app.drain_background_chat_jobs(&h.ctx);
        finish_slot_worker_for_test(&mut h.app, bg_tab);
        h.app.poll_control_jobs(&h.ctx);
        let got_dry = reply_dry.try_recv().expect("dry run's batch answered");
        assert_eq!(got_dry["ok"], true, "{got_dry}");
        assert!(got_dry["result"]["failed"].is_null(), "{got_dry}");
        assert!(h.app.preferences.library_recent.is_empty(), "a dry run's batch must not keep library_recent");

        // Successful batch MUST record the library entry in library_recent.
        let (req_ok, reply_ok) = ControlRequest::new(
            "engine.batch",
            json!({"commands": [
                {"command": "sketch.create", "params": {"plane": "XY", "name": "SMatOk"}},
                {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                {"command": "sketch.finish", "params": {}},
                {"command": "material.assign", "params": {"bodies": ["Base"], "entry": entry}},
            ]}),
        );
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req_ok);
        h.app.drain_background_chat_jobs(&h.ctx);
        finish_slot_worker_for_test(&mut h.app, bg_tab);
        h.app.poll_control_jobs(&h.ctx);
        let got_ok = reply_ok.try_recv().expect("ok batch answered");
        assert_eq!(got_ok["ok"], true, "{got_ok}");
        assert!(got_ok["result"]["failed"].is_null(), "{got_ok}");
        assert_eq!(
            h.app.preferences.library_recent.front().map(String::as_str),
            Some(entry.as_str()),
            "adopted background sketch batch must record material.assign entry in library_recent"
        );
    }

    #[test]
    fn read_only_joint_sweep_runs_ahead_while_apply_stays_on_window() {
        let sweep_read = json!({"joint": "Rail", "from": 10, "to": 0, "step": 1});
        let sweep_false = json!({"joint": "Rail", "from": 10, "to": 0, "step": 1, "apply": false});
        let sweep_apply = json!({"joint": "Rail", "from": 10, "to": 0, "step": 1, "apply": true});
        for params in [&sweep_read, &sweep_false] {
            assert!(steady("joint.sweep", params), "{params}");
            assert!(answered_ahead("joint.sweep", params), "{params}");
        }
        assert!(!steady("joint.sweep", &sweep_apply));
        assert!(!answered_ahead("joint.sweep", &sweep_apply));
        for (id, params) in [
            ("joint.find_limits", json!({"joint": "Rail", "step": 1})),
            ("motion.plot", json!({"study": "Push"})),
            (
                "route.check",
                json!({"anchors": [{"occurrence": "A:1", "point": [10, 5, 5]}, {"occurrence": "B:1", "point": [20, 5, 5]}], "study": "Push", "samples": 4}),
            ),
        ] {
            assert!(steady(id, &params), "{id}");
            assert!(answered_ahead(id, &params), "{id}");
        }
        let read_batch = json!({"commands": [{"command": "joint.sweep", "params": sweep_read}]});
        let read_ahead = reads_ahead("engine.batch", &read_batch);
        assert_eq!(read_ahead.len(), 1, "{read_ahead:?}");
        assert_eq!(read_ahead[0].0, "joint.sweep");
        let false_batch = json!({"commands": [{"command": "joint.sweep", "params": sweep_false}]});
        let false_ahead = reads_ahead("engine.batch", &false_batch);
        assert_eq!(false_ahead.len(), 1, "{false_ahead:?}");
        assert_eq!(false_ahead[0].0, "joint.sweep");
        let applied_first = json!({"commands": [{"command": "joint.sweep", "params": sweep_apply}]});
        assert!(reads_ahead("engine.batch", &applied_first).is_empty());
        let applied_after = json!({"commands": [
            {"command": "motion.plot", "params": {"study": "Push"}},
            {"command": "joint.sweep", "params": sweep_apply},
        ]});
        let before_apply = reads_ahead("engine.batch", &applied_after);
        assert_eq!(before_apply.len(), 1, "{before_apply:?}");
        assert_eq!(before_apply[0].0, "motion.plot");
    }
}
