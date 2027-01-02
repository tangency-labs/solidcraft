//! Programmatic control of the running app (agents, tests).
//!
//! Methods (JSON lines over the host's transport, `{"id", "method", "params"}`):
//! - `engine.execute {command, params}`: run any command with JSON parameters (no dialogs)
//! - `engine.script {commands: [...]}`: run a command script
//! - `engine.batch {commands: [...], rollback?}`: the steps in one request, each as
//!   `engine.execute` runs it; stops at the first failure and goes back to the checkpoint
//!   (per-step results, `failed`, `undone`, `rolled_back`). Refused (`engine.batch unavailable: …`)
//!   when a step loads a file; with the agent cursor shown, the pointer acts out a short summary
//!   of it first
//! - `engine.commands`: every command with tab, panel, params and enablement
//! - `document.inspect {measure?}`: the design (parameters, timeline, bodies, sketches)
//! - `document.export`, `document.import {text, name?}`, `document.saved {revision}`: the design
//!   for a host that keeps the files itself (#8517)
//! - document.close {document_id?}: close the active clean design, refusing unsaved changes
//!   or a tab switched since document.revision (#18781); the last tab becomes blank.
//! - `ui.inspect`: UI state, viewport rect, camera, tool and dialog
//! - `ui.drag {x0, y0, x1, y1, button?, shift?, ctrl?, steps?, hold?}` (box selection, navigation;
//!   `hold` keeps the button down that many frames before moving);
//!   `ui.selection` (selection, dialog inputs, hover, drawn sketch dimensions);
//!   `ui.sketchToScreen {points: [[x,y]…]}` (screen points of active-sketch coordinates); `ui.editFeature {feature}` (edit dialog)
//! - `ui.set {...UiState fields}`; `ui.view {view: front|back|top|bottom|left|right|iso|home|fit, animate?: bool}` (snaps unless animate)
//! - `ui.start {command}`: like clicking the toolbar button (starts tools/dialogs)
//! - `ui.click {x, y, button?, shift?}`, `ui.move {x, y}`: real
//!   pointer input in screen points; `ui.scroll {x, y, delta}`: mouse-wheel input in
//!   points (zooms); `ui.key {key, cmd?, shift?}`, `ui.text {text}`
//! - `ui.screenshot {path?}`: PNG of the window; `ui.render {path, width?, height?, grid?, axes?, threads?, labels?}`:
//!   render of the model with the current camera, drawn on the app's GPU device, or by the CPU
//!   rasterizer in the web app and where the device cannot draw it (the reply's `renderer` names
//!   which), in the window's theme, with the section the viewport shows (no window needed); the
//!   ground grid and the origin's axes as the window shows them, unless `grid` or `axes` says;
//!   cosmetic thread marks unless `threads` is false
//! - `ui.icon_audit {reset?, stop?}`: collect/drain requested icon names, resolved masters and placeholder flags;
//! - `ui.panel_fixture {enabled?, preset?, translucency_percent?, reduced_motion?}`: opt-in synthetic content in the real panel host;
//!   `{}` observes the current host, probe and Session without ticking or model commands
//! - `ui.menu {x?, y?, target?, close?}`: open a context menu at a point (the viewport's marking
//!   menu, or a browser menu with `target: {type: body|sketch|component, …}`); without a point,
//!   the open menu and its items. `ui.menuPick {item}` runs an item by id or label;
//!   `ui.rename {text?, commit?}` finishes the rename box
//! - `ui.window {action: minimize|maximize|restore|toggle|close}`: what the title bar's buttons do
//! - `ui.confirm {accept?}`: the Delete confirmation (without `accept`: what it lists)
//! - `ui.shortcut {command, key?, slot?, replace?}`: a command's keys, or bind one ("" clears)
//! - `ui.help {item?: about|updates|shortcuts|report}`: the Help menu; returns the version and diagnostics
//! - `ui.prefs {...}`: the preferences (default_units, default_projection, nav, zoom_reverse,
//!   orbit_around, msaa, length_decimals, angle_decimals); returns them all
//! - `ui.capture {action?: capture|revert|cancel}`: the Capture Position question
//! - `ui.recover {action?: recover|discard|later, id?}`: the "Recover unsaved design?" prompt
//! - `ui.agent_cursor {show?, speed?: 1–5 (times) | "instant", follow_camera?}`: the agent cursor
//!   (#35); while it is shown, `engine.execute` first glides to the command's button and picks
//!   and replies once the command has run (`"animate": false` skips that one call)
//! - `ui.resize {width, height}`, `app.quit`
//!
//! `control.pending` and `control.cancel` belong to the connection: its host answers them
//! (`solidcraft_control::server`) through each request's [`ControlRequest::ticket`].

use solidcraft_engine::geom::prelude::*;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use solidcraft_engine::io::vfs;
use solidcraft_engine::schema::ParamCheck;
use solidcraft_engine::{batch_params, timing};
use solidcraft_viewport::{Camera, StandardView};

use crate::SolveApp;
use crate::control_params as params;

// The request, its reply and the design watch are the shared control channel's
// (`solidcraft_control`); SolidCraft's handlers below answer them.
pub(crate) use solidcraft_control::{ControlRequest, ControlResponse, DOCUMENT_WATCH, DocumentWatch, cancelled_chat_response, chat_turn_cancelled};

/// Publish the active design for subscribed connections ([`DocumentWatch`]). Called at the end of
/// each frame's logic (which runs while the window is hidden too) and of its drawing, so a
/// change made in either goes out in that frame.
pub(crate) fn publish_design(app: &mut SolveApp, watch: &DocumentWatch) {
    app.finish_module_replies();
    if !watch.subscribed() {
        app.open_designs_seen = None;
        return;
    }
    // The opened and closed events go first: a connection woken by the publish sends what is
    // posted by then, so they come ahead of this frame's `design.changed`.
    post_open_close(app, watch);
    publish_revision(app, watch);
}

/// Publish the active design's id and revision on `watch`, with its features' components and own
/// fingerprints while a connection asked for the features that changed and the watch lacks this
/// revision's (#25222). The revision.
fn publish_revision(app: &mut SolveApp, watch: &DocumentWatch) -> u64 {
    let revision = app.session.design_revision();
    let id = &app.session.document_id;
    let in_progress = app.session.live_drag_open();
    if watch.wants_features(id, revision) {
        let doc = &app.session.doc;
        let fingerprints = app.session.model.own_fingerprints(doc);
        let features = doc
            .features
            .iter()
            .zip(fingerprints)
            .map(|(f, (id, fingerprint))| solidcraft_control::KeptFeature { id, component: f.component, fingerprint })
            .collect();
        watch.publish_features_live(id, revision, features, in_progress);
    } else {
        watch.publish_live(id, revision, in_progress);
    }
    revision
}

/// Compares the open designs after one control request, so a design that one request opens and
/// the next closes in the same frame is reported too. `design.changed` still goes out once a frame.
pub(crate) fn post_request_open_close(app: &mut SolveApp) {
    let watch = app.design_watch;
    if watch.subscribed() {
        post_open_close(app, watch);
    }
}

/// The open designs as `(document_id, path, read_only)`, in tab order.
fn open_designs(app: &SolveApp) -> Vec<(String, Option<String>, bool)> {
    crate::documents::open_sessions(app).into_iter().map(|s| (s.document_id.clone(), s.path.clone(), s.read_only)).collect()
}

/// Posts `design.opened` and `design.closed` for the open designs that changed since the last
/// frame while somebody is subscribed. The first frame of a subscription only takes the set.
fn post_open_close(app: &mut SolveApp, watch: &DocumentWatch) {
    let now = open_designs(app);
    if let Some(seen) = app.open_designs_seen.take() {
        for (id, path, read_only) in &now {
            if !seen.iter().any(|(old, _, _)| old == id) {
                watch.post("design.opened", json!({"document_id": id, "path": path, "read_only": read_only}));
            }
        }
        for (id, path, _) in &seen {
            if !now.iter().any(|(new, _, _)| new == id) {
                watch.post("design.closed", json!({"document_id": id, "path": path}));
            }
        }
    }
    app.open_designs_seen = Some(now);
}

/// Posts `design.saved` after a save of the design file finished on success. `document_id` is the
/// saved design's; `previous` is the path it had before the save.
pub(crate) fn post_design_saved(app: &mut SolveApp, document_id: &str, previous: Option<String>) {
    let path = app.session.path.clone();
    let disk = app.session.disk;
    post_design_saved_for(app, document_id, path, disk, previous);
}

/// [`post_design_saved`] for a specific tab's saved `path` and `disk` stamp (active or background).
pub(crate) fn post_design_saved_for(
    app: &mut SolveApp,
    document_id: &str,
    path: Option<String>,
    disk: Option<solidcraft_engine::io::design_lock::FileStamp>,
    previous: Option<String>,
) {
    let watch = app.design_watch;
    if !watch.subscribed() {
        return;
    }
    // A design opened since the last comparison is reported first, so its save never comes before
    // its `design.opened` (a script that starts a design and saves it, a save held behind a load).
    post_open_close(app, watch);
    // The old file is named only when the design moved to another path.
    let previous_path = previous.filter(|old| match path.as_deref() {
        Some(new) => !crate::documents::same_path(old, new),
        None => true,
    });
    let disk = disk.map(|d| json!({"len": d.len, "modified_ns": d.modified_ns.map(|n| n.to_string())}));
    watch.post("design.saved", json!({"document_id": document_id, "path": path, "previous_path": previous_path, "disk": disk}));
}

pub enum Outcome {
    Done(Value),
    Screenshot {
        path: Option<String>,
    },
    /// Reply will be sent on a later frame (`assistant.wait`), without blocking the UI thread.
    Deferred,
}

fn ok(v: Value) -> Outcome {
    Outcome::Done(json!({"ok": true, "result": v}))
}
fn err(e: impl std::fmt::Display) -> Outcome {
    let text = e.to_string();
    let mut reply = json!({"ok": false, "error": text});
    if let Some(reason) = solidcraft_engine::panels::commands::structured_error(&text) {
        reply["panel_error"] = reason;
    }
    if let Some(reason) = solidcraft_engine::plugin::structured_tool_error(&text) {
        reply["plugin_error"] = reason;
    }
    Outcome::Done(reply)
}
fn wrap(r: Result<Value, String>) -> Outcome {
    match r {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

/// The design's own Sketches folder (`Visibility::hidden_folders`), which `showSketches` sets.
const SKETCHES_FOLDER: &str = "c0/sketches";

/// The open dialog as `ui.inspect`, `ui.start` and `ui.editFeature` report it: its command, its
/// picks and what OK runs, in the commands' own terms rather than the form's internals (#9087).
fn dialog_state(app: &SolveApp) -> Value {
    // No feature dialog: the "Recover unsaved design?" prompt, if it is up (answer it with ui.recover).
    let Some(d) = app.dialog.as_ref() else { return crate::recovery_ui::describe(app).unwrap_or(Value::Null) };
    let runs = crate::dialogs::apply_commands(app, d);
    json!({
        "command": d.command(),
        "title": crate::dialogs::report_title(d),
        "editing": d.editing.map(|(feature, _)| feature),
        "inputs": d.inputs.iter().enumerate().map(|(i, input)| json!({"label": input.label, "items": input.items, "active": i == d.active})).collect::<Vec<_>>(),
        "error": d.error,
        "commands": runs.as_ref().ok().map(|cmds| cmds.iter().map(|(command, params)| json!({"command": command, "params": params})).collect::<Vec<_>>()),
        "waiting": runs.err(),
    })
}

/// The windows open beside the model (#9087), each named by what opens it: the command
/// `ui.start` takes, or the `ui.help` item.
fn open_windows(app: &SolveApp) -> Vec<&'static str> {
    let configuration_options = app.insert_design_options.as_ref();
    [
        (app.params.is_some(), "parameters.change"),
        (app.design_properties.as_ref().is_some_and(|d| !d.edits_component()), "document.metadata"),
        (app.design_properties.as_ref().is_some_and(|d| d.edits_component()), "component.metadata"),
        (app.sketch_report.is_some(), "sketch.inspect"),
        (app.weld_import.is_some(), crate::weld_import::COMMAND),
        (app.design_report.is_some(), "document.inspect"),
        (app.bom.is_some(), "assembly.bom"),
        (app.material_card_review.is_some(), "material.properties.validate"),
        (configuration_options.is_some(), configuration_options.map_or("", crate::insert_design_options::Ask::window_id)),
        (app.help.about, "about"),
        (app.updater.open, "updates"),
        (app.keymap.open, "shortcuts"),
        (app.crashes.open, "crashes"),
        (app.issue_report.draft.is_some(), "report"),
        (app.messages.open, "messages"),
        (app.review.open, "view.review"),
    ]
    .into_iter()
    .filter_map(|(open, command)| open.then_some(command))
    .collect()
}

/// What a start or an edit opened: the tool, the dialog and the windows. `pending` while it
/// waits for the history to compute first; it opens on a later frame (`ui.inspect` shows it).
fn started(app: &SolveApp) -> Value {
    json!({
        "tool": app.tool.as_ref().map(|t| t.cmd),
        "dialog": dialog_state(app),
        "windows": open_windows(app),
        "pending": app.pending_feature_edit.is_some() || app.start_after_roll.is_some() || app.sketch_refreshes.contains_key(&app.session.uid),
        "status": app.status.as_ref().map(|(text, _, error)| json!({"text": text, "error": error})),
    })
}

/// `UiState` as `ui.inspect` and `ui.set` report it, with the browser's view of the design
/// (kept in the session) under the names the UI state used to give it.
fn ui_state(app: &SolveApp) -> Value {
    let mut u = serde_json::to_value(&app.ui).unwrap_or_default();
    let v = &app.session.visibility;
    if let Some(o) = u.as_object_mut() {
        o.insert("showOrigin".into(), json!(app.origin_shown()));
        o.insert("showSketches".into(), json!(!app.session.folder_hidden(SKETCHES_FOLDER)));
        o.insert("hiddenProfiles".into(), json!(v.hidden_profiles));
        o.insert("shownDims".into(), json!(v.shown_dimensions));
        o.insert("lockedBodies".into(), json!(v.locked_bodies));
    }
    u
}

/// Run one command as `engine.execute` does: through `app.run`, then the first-body fit and the
/// camera the command asked for.
pub(crate) fn execute(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    if solidcraft_engine::panels::commands::is_command(id) {
        // No first-body meshing, camera-follow or fit tail for application layout.
        return app.run(id, params);
    }
    // User bindings live in the UI. A bridged agent needs the same key the menus show,
    // including null for a cleared binding; the standalone engine keeps its defaults.
    if id == "engine.commands" {
        let mut commands = app.session.execute(id, &params).map_err(|e| e.to_string())?;
        if let Some(rows) = commands.as_array_mut() {
            for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                let key = row.get("id").and_then(Value::as_str).and_then(|id| crate::keymap::effective(app, id));
                row.insert("shortcut".into(), json!(key));
                if let Some(action) =
                    row.get("id").and_then(Value::as_str).and_then(solidcraft_engine::panels::ContextualPanelAction::from_command_id)
                {
                    let reason = app.panel_contextual_disabled_reason(action);
                    row.insert("enabled".into(), json!(reason.is_none()));
                    row.insert("disabled_reason".into(), json!(reason));
                }
            }
        }
        return Ok(commands);
    }
    // `view.pick` is answered by the viewport, not the engine: pixels and rays need the
    // window's camera and pick index, and the command must not touch the document, the
    // selection or the undo stack. Intercepted here so `engine.execute` and `engine.batch`
    // (and through them MCP `execute` and `batch`) reach it like any other command.
    if id == "view.pick" {
        return crate::view_pick::pick_command(app, &params);
    }
    // Eligibility follows the same case-insensitive IDs as the engine.
    let fit_id = solidcraft_engine::find_command(id).map_or(id, |spec| spec.id);
    let fit_command = !matches!(
        fit_id,
        "view.fit"
            | "view.home"
            | "view.tool"
            | "view.tool.zoom"
            | "view.pan_mode"
            | "view.orbit_mode"
            | "view.zoom_mode"
            | "view.spin"
            | "view.visual_style"
            | "view.body_styles"
            | "body.visual_style"
            | "view.wireframe"
            | "view.grid"
            | "view.quick_measure"
            | "view.ground_shadow"
            | "view.navigation_bar"
            | "view.browser"
            | "view.timeline"
            | "view.parts_library"
            | "view.review"
            | "view.ribbon_tabs_only"
            | "view.toolbar_reset_all"
            | "view.next_tab"
            | "view.previous_tab"
            | "view.layout"
            | "view.navigate"
            | "view.level"
            | "view.roll_left"
            | "view.roll_right"
            | "view.ambient_occlusion"
            | "view.isolate_others"
            | "view.perspective"
            | "view.angle_readout"
            | "view.graphics_preset"
            | "view.history_layout"
            | "timeline.play"
            | "browser.expand_all"
            | "browser.expand_visible"
            | "browser.collapse_all"
            | "select.mode"
            | "select.dimensions_on_click"
    ) && !fit_id.starts_with("settings.");
    // History changes and session swaps can return to the first-body fitting window.
    let history_may_fit = app.session.undo.len() <= 2
        || SWITCHES_DESIGN.contains(&fit_id)
        || (OPENS_A_TAB.contains(&fit_id) && params.get("new_tab").and_then(Value::as_bool) == Some(true))
        || matches!(fit_id, "edit.undo" | "edit.restore_checkpoint" | "doc.open" | "doc.recover" | "sketch.finish");
    // A previewed step (`motion.play` with `preview`) only shows a pose: it adds no body, so it
    // never fits the view. It adds no undo step either, so the history stays short and the check
    // below placed the world, the last step's shown moves included, before every step: about 50
    // ms a step on a large assembly, most of the time a script playing a study live took.
    // Nor does a reading.
    let shows_only = (fit_id == "motion.play" && params.get("preview").and_then(Value::as_bool) == Some(true))
        || solidcraft_engine::control_pending::command_reads_only(fit_id);
    // Placement failure does not establish an empty model. Keep its camera and
    // let the existing placement diagnostic explain the unavailable world.
    let was_empty = fit_command && !shows_only && history_may_fit && app.session.world_state().is_ok_and(|world| world.bodies.is_empty());
    app.docs.camera_recalled = false;
    // (a program reads the answer: its command waits for no weld's bead in the queue, it builds it)
    let r = app.run_now(id, params);
    // Update Links in a part edited in place reads the assembly around it too, as its button does.
    if r.is_ok() && is_command(Some(id), "component.update_links") && app.edit_in_place.active.is_some() {
        crate::edit_in_place::refresh(app);
    }
    if r.is_ok()
        && was_empty
        && app.session.forms_prototype.is_none()
        // A design opened with its remembered camera shows it as it was left (#23271).
        && !app.docs.camera_recalled
        && app.session.active_sketch.is_none()
        // Cheap test first: placing the world (`world_state`) after every step of a batch in a
        // design with components placed every component's bodies again once per step.
        && app.session.undo.len() <= 2
        && crate::open_meshing::session_world(&app.session).bodies.len() == 1
    {
        app.fit_view();
    }
    // After the first-body fit, so a camera the command asked for (`view.apply`) wins.
    app.follow_view_request(false);
    r
}

/// A batch step's command id.
pub(crate) fn command(step: &Value) -> Option<&str> {
    step.get("command").or_else(|| step.get("id")).and_then(Value::as_str)
}

pub(crate) fn save_command(step: &Value) -> Option<&'static str> {
    let id = solidcraft_engine::find_command(command(step)?)?.id;
    matches!(id, "file.save" | "file.save_as").then_some(id)
}

/// A batch step's parameters: missing or null is no parameters; text or a list is refused.
pub(crate) fn step_params(step: &Value) -> Result<Value, String> {
    let p = solidcraft_engine::step_params(step).map_err(|e| e.to_string())?;
    Ok(if p.is_null() { json!({}) } else { p })
}

/// A script step's parameters, as [`step_params`] reads them, with what the script's `about` says
/// about its steps (`solidcraft_engine::script_step_params`, #34235).
fn script_step_params(script: &Value, step: &Value) -> Result<Value, String> {
    let p = solidcraft_engine::script_step_params(script, step).map_err(|e| e.to_string())?;
    Ok(if p.is_null() { json!({}) } else { p })
}

/// Most steps in one `engine.batch` (as in the MCP `batch` tool).
pub(crate) const MAX_BATCH: usize = 10_000;

/// Commands that load a file: through `engine.execute` they go to the app's file loader
/// (`file_load::control`: off the window thread, with progress and Cancel), which a batch would
/// bypass.
const LOADS_A_FILE: [&str; 5] = ["doc.open", "file.insert_step", "file.insert_mesh", "pointcloud.insert", "pointcloud.reload"];

/// Edit in Place, Finish Edit, the next or previous tab, Show Design and Close design change the
/// active design tab: a batch's rollback, or a script's later steps, would land in the wrong design.
const SWITCHES_DESIGN: [&str; 6] =
    ["component.edit_in_place", "component.finish_edit", "view.next_tab", "view.previous_tab", "document.activate", "document.close"];

/// Commands that open a design in a tab of its own, and show it, when `new_tab` is true.
const OPENS_A_TAB: [&str; 2] = ["file.new", "doc.open"];

/// `command` names the command `id`, in any of the spellings the engine takes.
fn is_command(command: Option<&str>, id: &str) -> bool {
    command.and_then(solidcraft_engine::find_command).is_some_and(|spec| spec.id == id)
}

/// The command of `step` when it goes to another design's tab.
fn switches_design(step: &Value) -> Option<&'static str> {
    let new_tab = step.get("params").and_then(|p| p.get("new_tab")).and_then(Value::as_bool) == Some(true);
    SWITCHES_DESIGN.into_iter().chain(OPENS_A_TAB.into_iter().filter(|_| new_tab)).find(|id| is_command(command(step), id))
}

/// Package I/O runs through the dedicated worker, so it cannot share a synchronous batch.
fn has_plugin_management_steps(steps: &[Value]) -> bool {
    steps
        .iter()
        .any(|step| batch_step_command(step).is_some_and(|id| id.eq_ignore_ascii_case("plugin.install") || id.eq_ignore_ascii_case("plugin.remove")))
}

/// Why `engine.batch` refuses these steps before running any: a step loads a file or switches
/// to another design (send such steps one by one).
pub(crate) fn batch_refusal(steps: &[Value]) -> Option<String> {
    if steps.iter().any(|step| batch_step_command(step).is_some_and(|id| id.eq_ignore_ascii_case("plugin.run"))) {
        return Some(tr!("ui.plugin_standalone").into());
    }
    if has_plugin_management_steps(steps) {
        return Some(tr!("ui.plugin_management_standalone").into());
    }
    if let Some((i, c)) = steps.iter().enumerate().find_map(|(i, step)| switches_design(step).map(|c| (i, c))) {
        return Some(format!("engine.batch unavailable: step {i} ({c}) switches to another design"));
    }
    let (i, c) = steps.iter().enumerate().find_map(|(i, step)| LOADS_A_FILE.into_iter().find(|id| is_command(command(step), id)).map(|c| (i, c)))?;
    Some(format!("engine.batch unavailable: step {i} ({c}) loads a file"))
}

/// A batch step's command id (the agent cursor points at its toolbar button).
pub(crate) fn batch_step_command(step: &Value) -> Option<&str> {
    command(step)
}

fn form_validation_refusal(app: &SolveApp, steps: &[Value]) -> Option<&'static str> {
    (app.apply_off_thread.is_some() && steps.iter().any(|step| is_command(command(step), "form.prototype.validate")))
        .then_some("send form.prototype.validate as a separate engine.execute request so its CAD check can run in the background")
}

/// `engine.batch {commands, rollback?, timings?, profile?}`: the steps in one request, so in one
/// frame (#743). With `timings` the reply adds each step's time and `total_ms`, with `profile`
/// each step's kernel share too (`solidcraft_engine::timing`, #1833); a reading answered ahead on
/// a copy ([`crate::control_job::ReadAnswers`]) reports the copy's time, which `total_ms` counts. Each
/// step runs as `engine.execute` runs it; the first failure stops the batch and, with
/// `rollback` (the default), the design goes back to its checkpoint. Step failures are part of
/// the reply; refusals (`engine.batch unavailable: …`) come before anything runs, so the client
/// can send the steps one by one instead. A dry run (`discard` or `dry_run`) leaves the user's
/// library picks and places as they were: its client puts back only the design.
fn batch(app: &mut SolveApp, q: params::Batch) -> Outcome {
    let dry = q.discard || q.dry_run;
    holding_picks(app, dry, |app| batch_beside(app, q))
}

/// What `run` answers, with the user's library picks and places as they were before it when it is `dry`.
fn holding_picks<T>(app: &mut SolveApp, dry: bool, run: impl FnOnce(&mut SolveApp) -> T) -> T {
    let held = dry.then(|| crate::library_picks::Held::of(&app.preferences));
    let answer = run(app);
    if let Some(held) = held {
        held.put_back(&mut app.preferences);
        crate::library_picks::sync(&mut app.session, &app.preferences);
        crate::library_places::sync_rows(&mut app.session, &app.preferences, &mut app.library_places);
    }
    answer
}

/// The command of the first of `steps` when it would put another design in place of unsaved work in
/// front: the batch or script then runs in a tab of its own.
fn starts_beside(app: &SolveApp, steps: &[Value]) -> Option<&'static str> {
    let first = steps.first()?;
    crate::documents::replaces_unsaved(app, command(first)?, first.get("params"))
}

/// A step of a batch or script, as [`execute`] runs it. It can't open a tab for the steps after it,
/// so one that would drop unsaved work is not run.
fn execute_step(app: &mut SolveApp, id: &str, params: Value) -> Result<Value, String> {
    match crate::documents::replaces_unsaved(app, id, Some(&params)) {
        Some(id) => Err(crate::documents::keeps_unsaved(app, id)),
        None => execute(app, id, params),
    }
}

/// [`checked_batch`], in a tab of its own where its first step starts another design over unsaved
/// work. The tab goes again when nothing of the batch is to stay: it was refused or rolled back, or
/// it was a dry run (`discarded`: the design its client would put back never changed).
fn batch_beside(app: &mut SolveApp, q: params::Batch) -> Outcome {
    let Some(id) = starts_beside(app, &q.commands).filter(|_| batch_refusal(&q.commands).is_none()) else {
        return checked_batch(app, q);
    };
    let mut beside = match crate::documents::open_beside(app, id) {
        Ok(beside) => beside,
        Err(e) => return err(e),
    };
    beside.hold(app);
    let discard = q.discard;
    app.batch_beside = Some(beside);
    let mut outcome = checked_batch(app, q);
    // Taken by a save that ends the batch later: `batch_saved` goes on with it.
    let Some(beside) = app.batch_beside.take() else { return outcome };
    let Outcome::Done(reply) = &mut outcome else { return outcome };
    batch_ended_beside(app, &beside, discard, reply);
    outcome
}

/// The answer `reply` of a batch that ran in the tab opened for it ([`batch_beside`]).
fn batch_ended_beside(app: &mut SolveApp, beside: &crate::documents::Beside, discard: bool, reply: &mut Value) {
    let result = &mut reply["result"];
    let nothing_ran = result["failed"].is_object() && result["completed"] == 0;
    if discard || result.is_null() || nothing_ran || result["rolled_back"] == true {
        beside.take_back(app);
        if discard && let Some(o) = result.as_object_mut() {
            o.insert("discarded".into(), Value::Bool(true));
        }
        return;
    }
    let id = app.session.document_id.clone();
    beside.stays(app, &id, result);
}

/// [`batch`], its picks held.
fn checked_batch(app: &mut SolveApp, q: params::Batch) -> Outcome {
    let steps = &q.commands;
    if steps.len() > MAX_BATCH {
        return err(format!("engine.batch: commands must be an array of at most {MAX_BATCH} steps"));
    }
    if let Some(reason) = form_validation_refusal(app, steps) {
        return err(format!("engine.batch unavailable: {reason}"));
    }
    if app.services.persist_design.is_some() && steps.iter().any(|step| save_command(step).is_some()) {
        return err("send file.save or file.save_as as a standalone command to wait for browser storage");
    }
    let panels = steps.iter().filter(|step| command(step).is_some_and(solidcraft_engine::panels::commands::is_command)).count();
    if panels > 0 {
        if let Some(why) = batch_refusal(steps) {
            return err(why);
        }
        let rollback = q.rollback;
        if let Some(refusal) = solidcraft_engine::batch_preflight::check(steps, app.session.param_check, &["view.pick"]) {
            return ok(refusal.reply(steps.len(), rollback));
        }
        if rollback {
            if panels != steps.len() {
                return err(solidcraft_engine::panels::commands::error_text(solidcraft_engine::panels::error(
                    solidcraft_engine::panels::Rule::Capability,
                    "atomic mixed document/layout batches are unavailable; use rollback:false or separate transactions",
                )));
            }
            return wrap(app.run_panel_batch(steps).map_err(solidcraft_engine::panels::commands::error_text));
        }
        // Explicit sequential mode has per-command atomicity and no document
        // checkpoint; previous application changes are truthfully retained.
        let failing_before = solidcraft_engine::batch_failing::Before::read(&app.session);
        let mut results = Vec::new();
        for (i, step) in steps.iter().enumerate() {
            let result = command(step).ok_or_else(|| "missing command".to_string()).and_then(|id| execute_step(app, id, step_params(step)?));
            match result {
                Ok(result) => results.push(result),
                Err(error) => return ok(solidcraft_engine::panels::commands::sequential_failure(i, command(step), error, results)),
            }
        }
        return ok(failing_before.add_to(&app.session, json!({"completed":results.len(),"results":results,"undone":0})));
    }
    // (With the agent cursor shown, the pointer has already acted out a short summary of the
    // batch: `agent_cursor::intercept`.)
    if let Some(why) = batch_refusal(steps) {
        return err(why);
    }
    let rollback = q.rollback;
    // A step the batch would refuse at its turn refuses it now, before anything runs (#5853).
    if let Some(refusal) = solidcraft_engine::batch_preflight::check(steps, app.session.param_check, &["view.pick"]) {
        return ok(refusal.reply(steps.len(), rollback));
    }
    batch_steps(app, &q, q.coalesce_edits || defer_edit_runs())
}

/// Whether a batch's runs of `timeline.edit` steps, and of moves of sketch points, evaluate the
/// design once (`Session::set_defer_edit_refreshes`); `SOLIDCRAFT_BATCH_DEFER_EDITS=0` turns it off.
pub(crate) fn defer_edit_runs() -> bool {
    std::env::var("SOLIDCRAFT_BATCH_DEFER_EDITS").map_or(true, |v| v.trim() != "0")
}

/// Whether step `i` is an edit the next step of which goes on with its run
/// ([`batch_params::defers_to_next`]): it leaves the design for the last edit of the run to
/// evaluate.
pub(crate) fn defers_to_next_edit(steps: &[Value], i: usize, coalesce_edits: bool) -> bool {
    batch_params::defers_to_next_edit(steps, i, coalesce_edits)
}

/// The checkpoint and slice bounds of an active deferred run of edits in [`batch_steps`].
#[derive(Copy, Clone)]
struct ActiveEditRun {
    plan_idx: usize,
    checkpoint: u64,
    results_len: usize,
    rows_len: usize,
}

/// The steps of [`batch`], checked. With `defer`, each run of edits evaluates the design once; a
/// run that fails puts the design back to its checkpoint before the run and replays only that run
/// step by step so earlier steps are not re-executed, then restores the batch checkpoint on error
/// so the reply names the step that failed and rolls back the whole batch.
fn batch_steps(app: &mut SolveApp, q: &params::Batch, defer: bool) -> Outcome {
    let steps = &q.commands;
    let rollback = q.rollback;
    let profile = q.profile;
    let timed = profile || q.timings;
    let mut rows = Vec::new();
    let clock = timing::Clock::start();
    // The time of the readings answered ahead on a copy, before the run here (in `total_ms`).
    let mut ahead_ms = 0.0;
    // A held one: it takes no place of the checkpoints kept for a person, an agent or a tool, and none
    // that its steps take pushes it out.
    let own = json!({"internal": true, "held": true});
    let checkpoint = if rollback { app.run("edit.checkpoint", own).ok().and_then(|v| v["checkpoint"].as_u64()) } else { None };
    if let Some(id) = checkpoint.filter(|_| q.discard || q.dry_run) {
        app.session.dry_checkpoint(id);
    }
    let mut failing_before = solidcraft_engine::batch_failing::Before::read(&app.session);
    let mut results = Vec::with_capacity(steps.len());
    // Whether the step before left the design for the next edit to evaluate.
    let mut after_deferred = false;
    // With `coalesce_parameters`, each run of plain parameter edits rebuilds once (#5822); a run
    // whose combined edit is refused goes step by step, so a refused edit is named by its step.
    let coalesce = q.coalesce_parameters;
    let coalesce_edits = q.coalesce_edits;
    let plan = batch_params::plan(steps, coalesce);
    let mut plan_idx = 0;
    let mut defer_edits = defer;
    let mut active_run: Option<ActiveEditRun> = None;
    while let Some(run) = plan.get(plan_idx) {
        let mut replay_run = false;
        let singles = match run {
            batch_params::BatchRun::Step(i) => vec![*i],
            batch_params::BatchRun::Params { steps: indices, changes } => {
                let last_i = indices.last().copied().unwrap_or(0);
                let mut deferring = defer_edits && coalesce_edits && defers_to_next_edit(steps, last_i, true);
                if !after_deferred && deferring {
                    if let Some(rc) = app.run("edit.checkpoint", json!({"internal": true})).ok().and_then(|v| v["checkpoint"].as_u64()) {
                        active_run = Some(ActiveEditRun { plan_idx, checkpoint: rc, results_len: results.len(), rows_len: rows.len() });
                    } else {
                        deferring = false;
                    }
                }
                let in_run = deferring || after_deferred;
                after_deferred = deferring;
                app.session.set_defer_edit_refreshes(deferring);
                let (r, took) = timing::time(profile, || execute(app, "parameters.change", batch_params::combined_params(changes)));
                app.session.set_defer_edit_refreshes(false);
                match r {
                    Ok(v) => {
                        if timed {
                            rows.push(took.to_json(indices.first().copied().unwrap_or(0), "parameters.change"));
                        }
                        results.extend(batch_params::step_results(steps, indices, &v));
                        if in_run
                            && !deferring
                            && let Some(run) = active_run.take()
                        {
                            let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": run.checkpoint, "forget": true}));
                        }
                        plan_idx += 1;
                        continue;
                    }
                    Err(_) => {
                        if in_run
                            && let Some(run) = active_run.take()
                            && app.run("edit.restore_checkpoint", json!({"checkpoint": run.checkpoint})).is_ok()
                        {
                            results.truncate(run.results_len);
                            rows.truncate(run.rows_len);
                            after_deferred = false;
                            defer_edits = false;
                            plan_idx = run.plan_idx;
                            continue;
                        }
                        after_deferred = false;
                        indices.clone()
                    }
                }
            }
        };
        for i in singles {
            let Some(step) = steps.get(i) else { continue };
            // The last step, a save, is written on the `save` worker as an agent's save sent alone
            // is (`handle_saving_off_thread`): the batch is answered once it is taken up, as
            // `batch_saved` goes on from here.
            if i + 1 == steps.len()
                && !timed
                && !after_deferred
                && active_run.is_none()
                && let Some(save) = save_command(step)
                && !save_waits(app)
                && let Ok(params) = step_params(step)
                && let Some(caller) = app.batch_save_caller.take()
            {
                let tail = Box::new(BatchTail {
                    uid: app.session.uid,
                    document_id: app.session.document_id.clone(),
                    index: i,
                    command: command(step).map(str::to_string),
                    results: std::mem::take(&mut results),
                    checkpoint,
                    failing_before,
                    beside: app.batch_beside.take(),
                    revision: app.session.design_revision(),
                    discard: q.discard,
                });
                match crate::save_job::start_batch_save(app, save, params, caller, tail) {
                    Ok(()) => return Outcome::Deferred,
                    Err(tail) => BatchTail { results, failing_before, beside: app.batch_beside, .. } = *tail,
                }
            }
            // Implicit `timeline.edit` deferral requires a rollback checkpoint; explicit
            // `coalesce_edits` takes a local run checkpoint so it works with rollback:false too.
            let mut deferring = defer_edits && (coalesce_edits || checkpoint.is_some()) && defers_to_next_edit(steps, i, coalesce_edits);
            if !after_deferred && deferring {
                // An internal one: it takes no slot of the milestones a person or an agent keeps, nor
                // pushes out the batch's own.
                if let Some(rc) = app.run("edit.checkpoint", json!({"internal": true})).ok().and_then(|v| v["checkpoint"].as_u64()) {
                    active_run = Some(ActiveEditRun { plan_idx, checkpoint: rc, results_len: results.len(), rows_len: rows.len() });
                } else {
                    deferring = false;
                }
            }
            let in_run = deferring || after_deferred;
            after_deferred = deferring;
            app.session.set_defer_edit_refreshes(deferring);
            let (r, took) = timing::time(profile, || match command(step) {
                Some(id) => step_params(step).and_then(|p| execute_step(app, id, p)),
                None => Err("missing `command`".to_string()),
            });
            app.session.set_defer_edit_refreshes(false);
            // A reading answered ahead on a copy reports the copy's time.
            let ahead = app.read_answers.as_ref().and_then(|answers| answers.took_ahead());
            ahead_ms += ahead.map_or(0.0, |ahead| ahead.ms);
            if timed {
                rows.push(crate::control_job::step_timing(took, ahead, profile, i, command(step).unwrap_or_default()));
            }
            match r {
                Ok(v) => {
                    results.push(v);
                    if in_run
                        && !deferring
                        && let Some(run) = active_run.take()
                    {
                        let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": run.checkpoint, "forget": true}));
                    }
                }
                Err(e) => {
                    if in_run
                        && let Some(run) = active_run.take()
                        && app.run("edit.restore_checkpoint", json!({"checkpoint": run.checkpoint})).is_ok()
                    {
                        results.truncate(run.results_len);
                        rows.truncate(run.rows_len);
                        after_deferred = false;
                        defer_edits = false;
                        plan_idx = run.plan_idx;
                        replay_run = true;
                        break;
                    }
                    if let Some(run) = active_run.take() {
                        let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": run.checkpoint, "forget": true}));
                    }
                    let restored = checkpoint.is_some_and(|id| app.run("edit.restore_checkpoint", json!({"checkpoint": id})).is_ok());
                    if in_run && restored {
                        // Back at the checkpoint (`forget` alone drops it without restoring): run
                        // again step by step from there, under a checkpoint of its own.
                        if let Some(id) = checkpoint {
                            let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": id, "forget": true}));
                        }
                        return batch_steps(app, q, false);
                    }
                    let failed = json!({"index": i, "command": command(step), "error": e});
                    // `rolled_back`: the design really is back at its checkpoint.
                    let reply = json!({"completed": i, "results": results, "failed": failed, "undone": if restored { i } else { 0 }, "rolled_back": restored});
                    return ok(with_timings(reply, timed, rows, clock.ms() + ahead_ms));
                }
            }
        }
        if !replay_run {
            plan_idx += 1;
        }
    }
    if let Some(run) = active_run.take() {
        let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": run.checkpoint, "forget": true}));
    }
    let forgotten = checkpoint.and_then(|id| app.run("edit.restore_checkpoint", json!({"checkpoint": id, "forget": true})).ok());
    let reply = recovery_kept(json!({"completed": results.len(), "results": results, "undone": 0}), forgotten.as_ref());
    ok(with_timings(failing_before.add_to(&app.session, reply), timed, rows, clock.ms() + ahead_ms))
}

/// The `reply` of a batch that stands, with the recovery copies its steps discarded that are still
/// there, as dropping its checkpoint (`forgotten`) says.
fn recovery_kept(mut reply: Value, forgotten: Option<&Value>) -> Value {
    if let Some(kept) = forgotten.and_then(|v| v.get("recovery_kept")) {
        reply["recovery_kept"] = kept.clone();
    }
    reply
}

/// A batch whose last step, a save, is written on the `save` worker (`batch_steps`): what
/// [`batch_saved`] answers it with once the save is taken up.
pub(crate) struct BatchTail {
    /// The design the batch runs on.
    uid: u64,
    document_id: String,
    /// The save's step, and its command as the batch names it.
    index: usize,
    command: Option<String>,
    /// The results of the steps before it.
    results: Vec<Value>,
    checkpoint: Option<u64>,
    failing_before: solidcraft_engine::batch_failing::Before,
    /// The tab opened for the batch ([`batch_beside`]).
    beside: Option<crate::documents::Beside>,
    /// The design's revision when its save began.
    revision: u64,
    /// A dry run: nothing of it is to stay.
    discard: bool,
}

/// The reply of a batch whose last step, a save, ended with `saved`, as [`batch_steps`] gives it
/// for a save run here: its checkpoint dropped, or the design rolled back to it when the save
/// failed. The checkpoint is the batch's design's, in its own tab if another one is shown now.
pub(crate) fn batch_saved(app: &mut SolveApp, tail: BatchTail, saved: Result<Value, String>) -> Value {
    let BatchTail { uid, document_id, index, command, mut results, checkpoint, failing_before, beside, revision, discard } = tail;
    let owns = |session: &solidcraft_engine::Session| session.uid == uid && session.document_id == document_id;
    let shown = owns(&app.session);
    let restore = |app: &mut SolveApp, params: Value| -> Option<Value> {
        if shown {
            let (revision, selected) = (app.session.revision, app.session.selection.clone());
            let r = app.session.execute("edit.restore_checkpoint", &params).map_err(|e| e.to_string());
            let _ = app.after_command("edit.restore_checkpoint", &params, revision, selected, r.clone());
            r.ok()
        } else {
            app.docs.background_mut().find(|slot| owns(&slot.session)).and_then(|slot| {
                let result = slot.session.execute("edit.restore_checkpoint", &params).ok()?;
                if result.get("form_restored").and_then(Value::as_bool) == Some(true) {
                    slot.clear_forms();
                }
                Some(result)
            })
        }
    };
    match saved {
        Ok(v) => {
            results.push(v);
            let forgotten = checkpoint.and_then(|id| restore(app, json!({"checkpoint": id, "forget": true})));
            let reply = recovery_kept(json!({"completed": results.len(), "results": results, "undone": 0}), forgotten.as_ref());
            let owner = if shown { Some(&app.session) } else { app.docs.background().find(|session| owns(session)) };
            let mut reply = match owner {
                Some(session) => failing_before.add_to(session, reply),
                None => reply,
            };
            if let Some(beside) = &beside {
                // Nobody worked on in it while it was being saved.
                let as_saved =
                    if shown { !app.session.is_dirty() } else { app.docs.background().any(|session| owns(session) && !session.is_dirty()) };
                if discard && as_saved {
                    beside.take_back(app);
                    reply["discarded"] = json!(true);
                } else {
                    beside.stays(app, &document_id, &mut reply);
                }
            }
            reply
        }
        Err(e) => {
            // The person worked on in the tab opened for the batch while it was being saved.
            let now = if shown {
                Some(app.session.design_revision())
            } else {
                app.docs.background_mut().find(|slot| owns(&slot.session)).map(|slot| slot.session.design_revision())
            };
            if let Some(beside) = &beside
                && now.is_some_and(|now| now != revision)
            {
                let failed = json!({"index": index, "command": command, "error": e});
                let note = "the new design was changed while it was being saved, so it stays open and nothing was taken back";
                let mut reply = json!({"completed": index, "results": results, "failed": failed, "undone": 0, "rolled_back": false, "note": note});
                beside.tell(&document_id, &mut reply);
                if let Some(id) = checkpoint {
                    let _ = restore(app, json!({"checkpoint": id, "forget": true}));
                }
                beside.stays_unfinished(app);
                return reply;
            }
            let restored = checkpoint.and_then(|id| restore(app, json!({"checkpoint": id}))).is_some();
            if restored && let Some(beside) = &beside {
                beside.take_back(app);
            }
            let failed = json!({"index": index, "command": command, "error": e});
            json!({"completed": index, "results": results, "failed": failed, "undone": if restored { index } else { 0 }, "rolled_back": restored})
        }
    }
}

/// `engine.script {commands}` (or the bare array): each step runs as `engine.execute` runs it, so
/// the window follows it as it follows a batch step (#12629). The first failure stops the script,
/// and the steps before it stay. Its words are the engine script's, or the panel error when a step
/// is a panel command.
fn script(app: &mut SolveApp, p: &Value) -> Outcome {
    let steps = p.as_array().or_else(|| p.get("commands").and_then(Value::as_array));
    if steps.is_some_and(|steps| steps.iter().any(|step| batch_step_command(step).is_some_and(|id| id.eq_ignore_ascii_case("plugin.run")))) {
        return err(tr!("ui.plugin_standalone"));
    }
    if steps.is_some_and(|steps| has_plugin_management_steps(steps)) {
        return err(tr!("ui.plugin_management_standalone"));
    }
    let steps = match solidcraft_engine::script_steps(p) {
        Ok(steps) => steps,
        Err(e) => return err(e),
    };
    if let Some(reason) = form_validation_refusal(app, steps) {
        return err(format!("engine.script unavailable: {reason}"));
    }
    if app.services.persist_design.is_some() && steps.iter().any(|step| save_command(step).is_some()) {
        return err("send file.save or file.save_as as a standalone command to wait for browser storage");
    }
    if let Some(c) = steps.iter().find_map(switches_design) {
        return err(format!("engine.script unavailable: {c} switches to another design (send it on its own)"));
    }
    // It has no rollback: what its steps did stays, in the tab opened for them.
    let beside = match starts_beside(app, steps).map(|id| crate::documents::open_beside(app, id)).transpose() {
        Ok(beside) => beside,
        Err(e) => return err(e),
    };
    let panels = steps.iter().any(|step| command(step).is_some_and(solidcraft_engine::panels::commands::is_command));
    let mut results = Vec::with_capacity(steps.len());
    for (i, step) in steps.iter().enumerate() {
        let Some(id) = command(step) else {
            return if panels {
                Outcome::Done(json!({"ok": false, "error": "missing command", "step": i + 1}))
            } else {
                err(format!("script step {}: missing `command`", i + 1))
            };
        };
        match script_step_params(p, step).and_then(|params| execute_step(app, id, params)) {
            Ok(result) => results.push(result),
            // The new design did not start, so its tab holds nothing.
            Err(error) if i == 0 && beside.is_some() => {
                if let Some(beside) = &beside {
                    beside.take_back(app);
                }
                return err(format!("step 1 ({id}): {error}"));
            }
            Err(error) if panels => {
                let mut reply = json!({"ok": false, "error": error, "step": i + 1});
                if let Some(reason) = solidcraft_engine::panels::commands::structured_error(&error) {
                    reply["panel_error"] = reason;
                }
                return Outcome::Done(reply);
            }
            Err(error) => return err(format!("step {} ({id}): {error}", i + 1)),
        }
    }
    if let (Some(beside), Some(first)) = (&beside, results.first_mut()) {
        beside.tell(&app.session.document_id, first);
    }
    ok(json!(results))
}

/// A batch reply with `timings` and `total_ms` when they were asked for.
pub(crate) fn with_timings(mut reply: Value, timed: bool, rows: Vec<Value>, total_ms: f64) -> Value {
    if timed && let Some(o) = reply.as_object_mut() {
        o.insert("timings".into(), Value::Array(rows));
        o.insert("total_ms".into(), json!(timing::round_ms(total_ms)));
    }
    reply
}

/// Fixed path-hiding refusal when a confined caller targets an active design saved outside its
/// allowed folders (#26031).
pub(crate) const OUTSIDE_ACTIVE_DESIGN_ERR: &str = "the active design is outside the folders this caller may use; use document.list and document.activate to switch to a design in your folders, or doc.open / file.new with new_tab: true";

/// Whether `req` is confined to explicit caller folders (not an in-app assistant turn and without
/// `allow_open_design: true`), for the checks made again after it was accepted (pending
/// screenshots and queued file-load operations, #26031).
pub(crate) fn confined(req: &ControlRequest) -> bool {
    req.chat_turn.is_none()
        && req.params.get("allow_paths").is_some_and(Value::is_array)
        && req.params.get("allow_open_design").and_then(Value::as_bool) != Some(true)
}

/// The folders a requested picture is held to until it is written: those the active design must
/// still lie in then, for a [`confined`] caller, and those its file must lie in, when the caller
/// named one (without a name it goes to the temporary folder, which no caller has to name).
///
/// # Errors
/// The folders can't be told ([`request_scope_for_control`]). That is no "no limit": no picture
/// is taken (#42449 review).
pub(crate) fn screenshot_scopes(
    session: &solidcraft_engine::Session,
    req: &ControlRequest,
    named: bool,
) -> Result<(Option<vfs::PathScope>, Option<vfs::PathScope>), String> {
    let scope = request_scope_for_control(session, req)?;
    Ok((scope.clone().filter(|_| confined(req)), scope.filter(|_| named)))
}

/// Whether a scoped caller whose folders exclude the active design may still send this request:
/// only methods and commands that neither read nor change the active design, letting the caller
/// inspect open tabs, switch to an allowed tab, or open a new tab of its own (#26031).
fn allows_outside_active_design(method: &str, params: &Value) -> bool {
    if matches!(method, "mcp.options" | "engine.commands") {
        return true;
    }
    if !matches!(method, "engine.execute" | "command") {
        return false;
    }
    let Some(id) = command(params).and_then(solidcraft_engine::find_command).map(|spec| spec.id) else {
        return false;
    };
    let new_tab = params.get("params").and_then(|p| p.get("new_tab")).and_then(Value::as_bool) == Some(true);
    matches!(id, "document.list" | "document.activate" | "engine.commands" | "doc.recovery_list")
        || (new_tab && matches!(id, "file.new" | "doc.open"))
}

/// A request from an MCP server carries the folders its agent may use (`allow_paths`); every
/// file the request reaches must lie inside them (docs/mcp.md). `None`: it names none.
pub fn request_scope(app: &SolveApp, params: &Value) -> Result<Option<vfs::PathScope>, String> {
    request_scope_for_session(&app.session, params)
}

/// [`request_scope`] against a specific design session (including a background tab).
pub(crate) fn request_scope_for_session(session: &solidcraft_engine::Session, params: &Value) -> Result<Option<vfs::PathScope>, String> {
    request_scope_for_request(session, "", params, true)
}

/// [`request_scope`] for a control request against `session`, enforcing that a caller confined
/// to explicit folders (`allow_paths` without `allow_open_design: true` and outside an in-app
/// assistant turn) cannot read, edit, export, or replace an active design whose saved file lies
/// outside its folders (#26031).
pub(crate) fn request_scope_for_control(session: &solidcraft_engine::Session, req: &ControlRequest) -> Result<Option<vfs::PathScope>, String> {
    request_scope_for_request(session, &req.method, &req.params, req.chat_turn.is_some())
}

/// [`request_scope_for_control`] from unpacked request fields (for `Ahead::restart`).
pub(crate) fn request_scope_for_request(
    session: &solidcraft_engine::Session,
    method: &str,
    params: &Value,
    in_chat_turn: bool,
) -> Result<Option<vfs::PathScope>, String> {
    let Some(allowed) = params.get("allow_paths") else { return Ok(None) };
    let folders = |v: &Value| v.as_array().and_then(|a| a.iter().map(|r| r.as_str().map(std::path::PathBuf::from)).collect::<Option<Vec<_>>>());
    let Some(roots) = folders(allowed) else {
        return Err("`allow_paths` must be a list of folders".into());
    };
    // The folders the agent opened or saved a design in (#7181), judged as the open design's is.
    let designs = match params.get("design_folders") {
        None => Vec::new(),
        Some(v) => folders(v)
            .filter(|d| d.len() <= vfs::MAX_DESIGN_FOLDERS)
            .ok_or_else(|| format!("`design_folders` must be a list of at most {} folders", vfs::MAX_DESIGN_FOLDERS))?,
    };
    let allow_open_design = match params.get("allow_open_design") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| "`allow_open_design` must be a boolean".to_string())?,
    };
    // Plus the app's own recovery folder. The Assistant's working folder is the app's own as well.
    let (work, named) = solidcraft_engine::recovery::own_and_named(roots);
    let scope = vfs::PathScope::of_agent(solidcraft_engine::recovery::default_dir().into_iter().chain(work), named);
    let scope = designs.iter().fold(scope, |s, d| s.with_design_folder(d));
    // The in-app Assistant's user adds folders in Preferences, not with `--allow-path` (#34299).
    let scope = if in_chat_turn { scope.for_assistant() } else { scope };
    // An in-app assistant turn is attached to its tab, and a bridged MCP server without explicit
    // `--allow-path` flags (`allow_open_design: true`) follows whichever design is open in the app.
    if in_chat_turn || allow_open_design {
        return Ok(Some(scope.with_design(session.path.as_deref())));
    }
    // A caller confined to explicit folders must not read, edit, or close another session's saved
    // design; fixed message so the hidden path is not leaked (#26031).
    if let Some(path) = session.path.as_deref()
        && scope.check(path).is_err()
        && !allows_outside_active_design(method, params)
    {
        return Err(OUTSIDE_ACTIVE_DESIGN_ERR.into());
    }
    Ok(Some(scope))
}

/// What a picture of the view shows: the model as the window shows it (theme and colour vision
/// mode, the section the viewport shows: an open Section Analysis dialog's preview, a sketch's
/// Slice), with the grid and the origin's axes as `guides` says.
pub(crate) fn view_scene(app: &SolveApp, guides: solidcraft_engine::view::Guides) -> Result<solidcraft_viewport::Scene, String> {
    ViewLook::of(app, guides).scene(&app.session, &app.cam)
}

/// [`view_scene`] for a background design tab (its own session, camera, and section state).
pub(crate) fn view_scene_for(
    session: &solidcraft_engine::Session,
    cam: &Camera,
    preferences: &crate::prefs::Prefs,
    dark: bool,
    guides: solidcraft_engine::view::Guides,
) -> Result<solidcraft_viewport::Scene, String> {
    ViewLook::of_tab(session, preferences, dark, guides).scene(session, cam)
}

/// How the window shows a design, besides the design itself: its colours, the section it shows
/// and how the cut is hatched, the grid and the origin's axes. Taken on the window's thread; the
/// scene is built from it on any thread ([`ViewLook::scene`]).
struct ViewLook {
    palette: solidcraft_engine::view::Palette,
    section: Vec<solidcraft_engine::SectionPlane>,
    plain_cap: bool,
    one_hatch: bool,
    guides: solidcraft_engine::view::Guides,
    /// Draw the marks of cosmetic threads, as the viewport does.
    threads: bool,
}

impl ViewLook {
    /// The active design's look, as the viewport shows it.
    fn of(app: &SolveApp, guides: solidcraft_engine::view::Guides) -> ViewLook {
        let section = crate::viewport::section_planes(app);
        ViewLook::with(app.viewport_dark(), &app.preferences, section, !crate::viewport::section_hatch(app), guides)
    }

    /// A background design tab's look (its own section state).
    fn of_tab(
        session: &solidcraft_engine::Session,
        preferences: &crate::prefs::Prefs,
        dark: bool,
        guides: solidcraft_engine::view::Guides,
    ) -> ViewLook {
        ViewLook::with(dark, preferences, session.section_cuts(), !session.section_hatch, guides)
    }

    fn with(
        dark: bool,
        preferences: &crate::prefs::Prefs,
        section: Vec<solidcraft_engine::SectionPlane>,
        plain_cap: bool,
        guides: solidcraft_engine::view::Guides,
    ) -> ViewLook {
        let mut palette = crate::viewport::scene_palette(dark, preferences.color_vision);
        // The view's own background, one colour (#7688) or a gradient (#9230).
        if let Some(solidcraft_theme::ViewBackground { top: [r, g, b], middle, bottom: [r2, g2, b2] }) = preferences.viewport_background_colours() {
            palette.background = (solidcraft_viewport::Rgb(r, g, b), solidcraft_viewport::Rgb(r2, g2, b2));
            palette.background_middle = middle.map(|[r, g, b]| solidcraft_viewport::Rgb(r, g, b));
        }
        let one_hatch = preferences.section_hatch == crate::prefs::SectionHatch::One;
        ViewLook { palette, section, plain_cap, one_hatch, guides, threads: true }
    }

    /// `session` seen by `cam` in this look.
    fn scene(&self, session: &solidcraft_engine::Session, cam: &Camera) -> Result<solidcraft_viewport::Scene, String> {
        let mut scene = solidcraft_engine::view::scene_with_thread_markings(
            session,
            cam,
            &self.section,
            solidcraft_engine::view::world_curve_parts,
            &self.palette,
            self.guides,
            self.threads,
        )
        .map_err(|e| e.to_string())?;
        scene.plain_cap = self.plain_cap;
        if self.one_hatch {
            scene.part_hatch = None;
        }
        Ok(scene)
    }
}

/// The grid and the origin's axes as the window shows them (the Grid and Origin switches).
pub(crate) fn window_guides(app: &SolveApp) -> solidcraft_engine::view::Guides {
    solidcraft_engine::view::Guides {
        grid: (app.session.active_sketch.is_some() || app.ui.show_grid) && !crate::viewport::active_view(app).hide_grid,
        axes: app.origin_visible(),
        viewport_height_px: 0,
        ladder: crate::prefs::grid_ladder(&app.preferences, &app.session.doc.units),
    }
}

/// A picture of the view as the window shows it, RGBA, drawn on the GPU with the viewport's
/// pipelines (the renderer the app installs).
pub(crate) fn view_rgba(app: &SolveApp, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let mut guides = window_guides(app);
    guides.viewport_height_px = h;
    solidcraft_engine::capture::rgba(&view_scene(app, guides)?, &app.cam, w, h).map(|p| p.rgba)
}

/// [`view_rgba`] as PNG.
pub fn view_png(app: &SolveApp, w: u32, h: u32) -> Result<Vec<u8>, String> {
    let rgba = view_rgba(app, w, h)?;
    solidcraft_viewport::png(w as usize, h as usize, rgba).ok_or_else(|| "PNG encoding failed".to_string())
}

fn origin_shown_for(session: &solidcraft_engine::Session, preferences: &crate::prefs::Prefs) -> bool {
    if let Some(hidden) = session.visibility.origin_hidden {
        return !hidden;
    }
    match preferences.hide_origin {
        crate::prefs::OriginDisplay::Shown => true,
        crate::prefs::OriginDisplay::Automatic => automatic_origin_shown(session),
        crate::prefs::OriginDisplay::Hidden => false,
    }
}

/// The Automatic Origin: shown until the first sketch starts or the design has a body. Cancelling
/// that sketch removes its feature, which is what shows the Origin again.
pub(crate) fn automatic_origin_shown(session: &solidcraft_engine::Session) -> bool {
    use solidcraft_engine::doc::FeatureKind;
    let reach = session.doc.marker.unwrap_or(usize::MAX);
    session.model.state().bodies.is_empty()
        && session.active_sketch.is_none()
        && !session.doc.features.iter().take(reach).any(|f| matches!(f.kind, FeatureKind::Sketch { .. }))
}

/// [`view_png`] for a background design tab.
pub(crate) fn view_png_for(
    session: &solidcraft_engine::Session,
    cam: &Camera,
    preferences: &crate::prefs::Prefs,
    dark: bool,
    show_grid: bool,
    w: u32,
    h: u32,
) -> Result<Vec<u8>, String> {
    let guides = solidcraft_engine::view::Guides {
        grid: session.active_sketch.is_some() || show_grid,
        axes: origin_shown_for(session, preferences),
        viewport_height_px: h,
        ladder: crate::prefs::grid_ladder(preferences, &session.doc.units),
    };
    let scene = view_scene_for(session, cam, preferences, dark, guides)?;
    let rgba = solidcraft_engine::capture::rgba(&scene, cam, w, h).map(|p| p.rgba)?;
    solidcraft_viewport::png(w as usize, h as usize, rgba).ok_or_else(|| "PNG encoding failed".to_string())
}

/// Reply returned when a screenshot request cannot run because its design tab is not active.
pub(crate) fn background_screenshot_refusal() -> Value {
    json!({
        "ok": false,
        "error": format!(
            "{} `ui.screenshot` requires the design tab to be active; use `ui.render` to capture a background tab",
            solidcraft_control::NOT_RUN,
        ),
    })
}

pub fn handle(app: &mut SolveApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    as_agent_request(app, req, |app| handle_request(app, ctx, req))
}

/// [`handle`], except that an agent's `file.save` or `file.save_as` on the desktop is written on
/// the `save` worker the window's own Save uses (`save_job`, #29137): `Outcome::Deferred`, and
/// `save_job::tick` answers once the save is taken up. A save the window would not start there
/// at once runs here, as [`handle`] runs it. So is the save an agent's `engine.batch` ends with
/// ([`batch_steps`]): the steps before it run here, and the batch is answered once it is taken up.
pub(crate) fn handle_saving_off_thread(app: &mut SolveApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    let Some(command) = save_off_thread(app, req) else {
        app.batch_save_caller = batch_saves_off_thread(app, req).then(|| crate::save_job::BatchCaller::of(app, req)).flatten();
        let out = handle(app, ctx, req);
        app.batch_save_caller = None;
        return out;
    };
    as_agent_request(
        app,
        req,
        |app| if crate::save_job::start_control(app, command, req) { Outcome::Deferred } else { handle_request(app, ctx, req) },
    )
}

/// The save command an agent's request runs, when the desktop writes it on the `save` worker:
/// only where [`SolveApp::run`] would go straight to writing it, so every refusal and wait it has
/// (a file operation under way, a tab showing its saved model view-only, a Form being edited) stays
/// as it was. A design rebuilt beside the window ([`solidcraft_engine::Session::rechecking`]) is
/// written there too: the save waits for that rebuild, which the window must not (#45861).
/// The agents' off-thread preference and a headless app (`apply_off_thread` unset) keep it here.
fn save_off_thread(app: &SolveApp, req: &ControlRequest) -> Option<&'static str> {
    if !agent_saves_off_thread(app) || !matches!(req.method.as_str(), "engine.execute" | "command") {
        return None;
    }
    let id = save_command(&req.params)?;
    (!save_waits(app)).then_some(id)
}

/// Whether the desktop writes an agent's save on the `save` worker ([`save_off_thread`]).
fn agent_saves_off_thread(app: &SolveApp) -> bool {
    !cfg!(target_arch = "wasm32") && app.services.persist_design.is_none() && app.apply_off_thread.is_some() && app.preferences.agent_off_thread
}

/// Whether a save would not go straight to writing in [`SolveApp::run`]: it waits, or is refused.
fn save_waits(app: &SolveApp) -> bool {
    let session = &app.session;
    app.file_load_holds()
        || app.file_picker.is_some()
        || app.saving.is_some()
        || crate::edit_in_place::saving_finish_host(app)
        || session.forms_prototype.is_some()
        || session.provisional
}

/// Whether an agent's `engine.batch` may write the save it ends with on the `save` worker
/// ([`batch_steps`] decides at that step). Not with `timings` or `profile`, which time the save
/// as it runs here.
fn batch_saves_off_thread(app: &SolveApp, req: &ControlRequest) -> bool {
    if !agent_saves_off_thread(app) || req.method != "engine.batch" {
        return false;
    }
    let timed = ["timings", "profile"].iter().any(|k| req.params.get(*k).and_then(Value::as_bool) == Some(true));
    !timed && req.params.get("commands").and_then(Value::as_array).and_then(|steps| steps.last()).and_then(save_command).is_some()
}

/// The reply to an agent's save written off the window thread, as `dispatch` and
/// `dispatch_checked` give it for one written here.
pub(crate) fn save_reply(result: Result<Value, String>, level: Option<ParamCheck>) -> Value {
    let mut reply = match wrap(result) {
        Outcome::Done(reply) => reply,
        Outcome::Screenshot { .. } | Outcome::Deferred => Value::Null,
    };
    if let (Some(level), Value::Object(o)) = (level, &mut reply) {
        o.insert("param_check".into(), json!(level.name()));
    }
    reply
}

/// Run `run` as an agent's request: counted as the agent's, with the feature checks settled
/// first, within its chat turn.
fn as_agent_request(app: &mut SolveApp, req: &ControlRequest, run: impl FnOnce(&mut SolveApp) -> Outcome) -> Outcome {
    // What a request does is an agent's action in usage statistics (`usage_stats`).
    #[cfg(feature = "usage-stats")]
    let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);
    // Opted in (`SOLIDCRAFT_AGENT_BACKGROUND_CHECKS=1`), an agent's request runs as the
    // window's own commands do: it settles the checks that have ended and does not wait for the
    // rest, so it can answer before the SMLib checks of its last features end (a check that then
    // refuses a feature fails it as it does for a command from the window).
    if agent_background_checks() {
        app.session.settle_feature_checks(false);
        return in_chat_turn(app, req, run);
    }
    // An agent's request reads and answers with every feature checked, as a script's does: the
    // checks the window left running end first, and its own evaluations wait for theirs. A
    // request from the control channel waits for them held, not here (`SolveApp::control_checks_wait`,
    // #29136): it gets here once a frame has settled them. `document.list` reads no design: in
    // the desktop it answers beside the checks, as the control channel takes it meanwhile.
    let background = app.session.background_checks();
    if !(app.control_checks_wait() && crate::control_job::lists_designs(req)) {
        app.session.set_background_checks(false);
        app.session.settle_feature_checks(true);
    }
    let app_only = std::mem::replace(&mut app.docs.app_only_caller, req.app_only);
    // Links such a model brings into the design are read again later within its folders.
    let brought_in =
        req.app_only.then(|| request_scope_for_control(&app.session, req).ok().flatten().map(|scope| (app.session.doc.clone(), scope))).flatten();
    let out = in_chat_turn(app, req, run);
    if let Some((before, scope)) = brought_in {
        crate::linked_source::remember_links_brought_in(&before.links, &app.session.doc.links, &scope);
    }
    app.docs.app_only_caller = app_only;
    app.session.set_background_checks(background);
    out
}

/// Run `run` within the chat turn `req` came from, if any.
fn in_chat_turn(app: &mut SolveApp, req: &ControlRequest, run: impl FnOnce(&mut SolveApp) -> Outcome) -> Outcome {
    if let Some(why) = crate::agent_chat::refuses_going_back(&mut app.agent_chat, &mut app.session, req) {
        return err(why);
    }
    let out = crate::agent_chat::with_tool_request(app, req.chat_turn.as_ref(), run);
    if let Outcome::Done(reply) = &out {
        crate::agent_chat::checkpoint_taken(&mut app.agent_chat, &mut app.session, req, reply);
    }
    out
}

/// Whether agents' requests leave feature checks running as the window's commands do
/// (`SOLIDCRAFT_AGENT_BACKGROUND_CHECKS=1`): off by default, so a reply has every feature checked.
pub(crate) fn agent_background_checks() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| env_switch_on(std::env::var("SOLIDCRAFT_AGENT_BACKGROUND_CHECKS").ok().as_deref()))
}

/// An environment switch is on when set to `1`, `true`, `yes` or `on` (in any case).
fn env_switch_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

/// Save commands sent to a browser answer after the same host write as the toolbar.
pub(crate) fn host_save(app: &mut SolveApp, req: &ControlRequest) -> bool {
    if app.services.persist_design.is_none() || !matches!(req.method.as_str(), "engine.execute" | "command") {
        return false;
    }
    let Some(id) = save_command(&req.params) else { return false };
    let start = |app: &mut SolveApp| {
        let scope = request_scope_for_control(&app.session, req)?;
        let level = request_param_check(&req.method, &req.params)?;
        let execute: params::Execute = params::parse(&req.params)?;
        vfs::scoped(scope, || crate::save_job::start_host(app, id, execute.params(), Some(req.reply.clone()), level))
    };
    if let Err(e) = start(app)
        && let Outcome::Done(reply) = err(e)
    {
        let _ = req.reply.send(reply);
    }
    true
}

/// Add the design's revision right before and right after a command ran to its reply
/// (`revisions`, beside `ok`): a client that sends several commands sees whether anyone else
/// changed the design in between, also while its command waited or computed.
pub(crate) fn say_revisions(reply: &mut Value, before: u64, after: u64) {
    if let Value::Object(o) = reply {
        o.insert("revisions".into(), json!({"before": before, "after": after}));
    }
}

fn handle_request(app: &mut SolveApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    if !matches!(req.method.as_str(), "engine.execute" | "command") {
        return run_request(app, ctx, req);
    }
    let before = app.session.design_revision();
    let mut out = run_request(app, ctx, req);
    if let Outcome::Done(reply) = &mut out {
        say_revisions(reply, before, app.session.design_revision());
    }
    out
}

fn run_request(app: &mut SolveApp, ctx: &egui::Context, req: &ControlRequest) -> Outcome {
    let level = match request_param_check(&req.method, &req.params) {
        Ok(level) => level,
        Err(e) => return err(e),
    };
    let scope = match request_scope_for_control(&app.session, req) {
        Ok(scope) => scope,
        Err(e) => return err(e),
    };
    if matches!(req.method.as_str(), "assistant.wait" | "ui.intent") {
        let mut p = req.params.clone();
        if let Some(o) = p.as_object_mut() {
            o.remove("allow_paths");
            o.remove("design_folders");
            o.remove("allow_open_design");
            o.remove("param_check");
        }
        let run = |app: &mut SolveApp, stored: Option<vfs::PathScope>| {
            if req.method == "ui.intent" {
                if let Some(why) = crate::documents::intent_replaces_unsaved(app, &p) {
                    return err(why);
                }
                // A scoped caller is authorised against the active design only. An intent that
                // switches or loads a design would let the rest of its batch run on another one.
                if stored.is_some()
                    && let Some(c) = app
                        .intent_commands(&p)
                        .iter()
                        .find_map(|step| switches_design(step).or_else(|| LOADS_A_FILE.into_iter().find(|id| is_command(command(step), id))))
                {
                    return err(format!("ui.intent: an intent runs {c}, which changes the active design; send it through engine.execute"));
                }
                return match app.post_module_intents(ctx, &p, req.reply.clone()) {
                    Ok(()) => {
                        // A caller with folders is authorised against this design and scope only:
                        // apply its intents now, inside them, rather than in a later frame where
                        // another request may have switched designs. The reply still follows the frame.
                        if stored.is_some() {
                            app.apply_module_intents(ctx);
                        }
                        Outcome::Deferred
                    }
                    Err(e) => err(e),
                };
            }
            let q: params::AssistantWait = match params::parse(&p) {
                Ok(q) => q,
                Err(e) => return err(e),
            };
            match crate::agent_chat::bridge::wait(app, ctx, req, q, stored) {
                Ok(Some(v)) => ok(v),
                Ok(None) => Outcome::Deferred,
                Err(e) => err(e),
            }
        };
        return match scope {
            Some(scope) => {
                let stored = scope.clone();
                vfs::scoped(Some(scope), || run(app, Some(stored)))
            }
            None => run(app, None),
        };
    }
    let in_chat_turn = req.chat_turn.is_some();
    let strip_document = !req.method.starts_with("assistant.") && req.params.get("document").is_some();
    if scope.is_none() && level.is_none() && !strip_document {
        return dispatch(app, ctx, &req.method, &req.params, in_chat_turn);
    }
    let mut p = req.params.clone();
    if let Some(o) = p.as_object_mut() {
        o.remove("allow_paths");
        o.remove("design_folders");
        o.remove("allow_open_design");
        o.remove("param_check");
        if strip_document {
            o.remove("document");
        }
    }
    let run = |app: &mut SolveApp| match level {
        Some(level) => dispatch_checked(app, ctx, &req.method, &p, level, in_chat_turn),
        None => dispatch(app, ctx, &req.method, &p, in_chat_turn),
    };
    match scope {
        Some(scope) => vfs::scoped(Some(scope), || run(app)),
        None => run(app),
    }
}

/// The request's `param_check` (#9184): how the commands of an `engine.execute`, `engine.batch`
/// or `engine.script` are checked against their contracts, whatever the app's own session level;
/// `None` when it names none (other methods ignore the field).
pub(crate) fn request_param_check(method: &str, params: &Value) -> Result<Option<ParamCheck>, String> {
    if !matches!(method, "engine.execute" | "command" | "engine.batch" | "engine.script") {
        return Ok(None);
    }
    match params.get("param_check") {
        None => Ok(None),
        Some(v) => v.as_str().and_then(ParamCheck::parse).map(Some).ok_or_else(|| "`param_check` must be off, warn or strict".to_string()),
    }
}

/// `dispatch` of an `engine.execute`, `engine.batch` or `engine.script` with its commands checked
/// at `level`, echoed in the reply as `param_check`, so a client can tell an app that checked
/// from an older one that ignored the field. The session goes back to its own level afterwards.
fn dispatch_checked(app: &mut SolveApp, ctx: &egui::Context, method: &str, p: &Value, level: ParamCheck, in_chat_turn: bool) -> Outcome {
    let mut out = if switches_design(p).is_some() {
        switch_checked(app, ctx, method, p, level, in_chat_turn)
    } else {
        let (own, uid) = (app.session.param_check, app.session.uid);
        app.session.param_check = level;
        let out = dispatch(app, ctx, method, p, in_chat_turn);
        app.session.param_check = own;
        // Left open behind another design ([`crate::documents::Beside`]).
        if let Some(slot) = app.docs.background_mut().find(|slot| slot.session.uid == uid) {
            slot.session.param_check = own;
        }
        out
    };
    if let Outcome::Done(Value::Object(o)) = &mut out {
        o.insert("param_check".into(), json!(level.name()));
    }
    out
}

/// A command that switches to another design, checked at `level` before it runs: it runs at the
/// app's own level, since the session it leaves and the one it brings in each keep theirs.
fn switch_checked(app: &mut SolveApp, ctx: &egui::Context, method: &str, p: &Value, level: ParamCheck, in_chat_turn: bool) -> Outcome {
    let warnings = match contract_check_before_run(command(p).unwrap_or_default(), p.get("params").unwrap_or(&Value::Null), level) {
        Ok(warnings) => warnings,
        Err(e) => return err(e),
    };
    let mut out = dispatch(app, ctx, method, p, in_chat_turn);
    if let Outcome::Done(v) = &mut out {
        add_param_warnings(v, warnings);
    }
    out
}

/// A call's parameters against its command's contract, for a command that does not run on a
/// session at `level` (one that switches design, one the file loader runs): `Err` refuses the
/// call, `Ok` holds the warnings for its result.
pub(crate) fn contract_check_before_run(id: &str, params: &Value, level: ParamCheck) -> Result<Vec<String>, String> {
    let issues: Vec<String> = solidcraft_engine::schema::issues(id, params).into_iter().map(|i| i.message).collect();
    match (level, issues.first()) {
        (ParamCheck::Strict, Some(first)) => Err(solidcraft_engine::params::bad(id, first.as_str()).to_string()),
        (ParamCheck::Warn, _) => Ok(issues),
        _ => Ok(Vec::new()),
    }
}

/// Add what `contract_check_before_run` found to a reply's result.
pub(crate) fn add_param_warnings(reply: &mut Value, warnings: Vec<String>) {
    if !warnings.is_empty()
        && let Some(o) = reply.get_mut("result").and_then(Value::as_object_mut)
    {
        o.insert("param_warnings".into(), json!(warnings));
    }
}

/// Run `f` on the params read as `T`, or refuse them.
fn with<T: DeserializeOwned>(p: &Value, f: impl FnOnce(T) -> Outcome) -> Outcome {
    match params::parse(p) {
        Ok(t) => f(t),
        Err(e) => err(e),
    }
}

/// Active viewport selection in `selection`, plus (for external callers only) any validated,
/// referenced pills in the Assistant composer under `picked_context`.
fn document_selection(app: &mut SolveApp, in_chat_turn: bool) -> Value {
    let viewport = solidcraft_engine::selection_context::selection_reply(&mut app.session);
    if in_chat_turn {
        return json!({"selection": viewport});
    }
    let picked = crate::agent_chat::composer_context_json(app);
    if picked.is_empty() {
        json!({"selection": viewport})
    } else {
        json!({
            "selection": viewport,
            "picked_context": picked,
        })
    }
}

fn dispatch(app: &mut SolveApp, ctx: &egui::Context, method: &str, p: &Value, in_chat_turn: bool) -> Outcome {
    crate::render_workspace::sync_backend(app);
    match method {
        "ui.blur" => ui_blur(app, ctx, p),
        "ui.panel_fixture" => {
            let result = crate::panel_runtime::control_specimen(app, p);
            if result.is_ok() && (p.get("enabled").is_some() || p.get("preset").is_some()) {
                ctx.request_repaint();
            }
            wrap(result)
        }
        "ui.status_fixture" => wrap(crate::viewport_status_fixture::control(app, p)),
        "ui.gpu_fixture" => ui_gpu_fixture(app, p),
        "ui.workspace" => with(p, |q| ui_workspace(app, q)),
        "ui.library" => match crate::parts_library::control(app, p) {
            Ok(v) => ok(v),
            Err(e) => err(e),
        },
        "engine.execute" | "command" => with(p, |q: params::Execute| {
            let (id, dry) = (q.command.clone(), q.dry_run);
            let params = q.params();
            wrap(holding_picks(app, dry, |app| match crate::documents::replaces_unsaved(app, &id, Some(&params)) {
                Some(id) => crate::documents::run_beside(app, id, params),
                None => execute(app, &id, params),
            }))
        }),
        "engine.batch" => with(p, |q| batch(app, q)),
        "ui.agent_cursor" => ui_agent_cursor(app, p),
        "engine.script" => script(app, p),
        "engine.commands" => wrap(execute(app, "engine.commands", json!({}))),
        "document.inspect" => wrap(app.session.execute("document.inspect", p).map_err(|e| e.to_string())),
        "document.revision" => wrap(app.session.execute("document.revision", p).map_err(|e| e.to_string())),
        // What is selected, described for an agent (the MCP server adds it to every reply).
        "document.selection" => ok(document_selection(app, in_chat_turn)),
        // A host that keeps the files itself (an editing embed, #8517).
        "document.export" => {
            // As a save, it has the part where a release still computing puts it.
            crate::joint_drag::land(app);
            wrap(crate::documents::export(&mut app.session))
        }
        "document.import" => wrap(crate::documents::import(app, p)),
        "document.saved" => wrap(crate::documents::saved(&mut app.session, p)),
        "document.close" => wrap(crate::documents::close_clean(app, p)),
        // The connection already counts as subscribed (`DocumentWatch::join`), and its events start
        // from this answer: published first, so no event repeats it and none older follows.
        "control.subscribe" => {
            let watch = app.design_watch;
            let revision = publish_revision(app, watch);
            let in_progress = app.session.live_drag_open();
            // The open designs are taken here too, so a tab opened before the next frame is reported.
            if app.open_designs_seen.is_none() {
                app.open_designs_seen = Some(open_designs(app));
            }
            // Only while a sketch drag is open, as on `design.changed` (#25965).
            let mut answer = json!({"document_id": app.session.document_id, "revision": revision});
            if in_progress && let Some(fields) = answer.as_object_mut() {
                fields.insert("in_progress".into(), Value::Bool(true));
            }
            ok(answer)
        }
        // The solved joint pose the preview shows: what a client follows a joint with (#19437).
        "control.joint_pose" => ok(crate::control_joint_pose::snapshot(app)),
        // What the MCP server bridged to this app shapes its output with (Preferences › AI).
        "mcp.options" => ok(json!({"compact": app.preferences.mcp_compact})),
        "ui.messages" => ok(crate::messages::control(app, p)),
        "ui.inspect" => ui_inspect(app),
        "ui.describe" => with(p, |q| wrap(app.describe_modules(ctx, q))),
        "ui.file" => with(p, |q| ui_file(app, q)),
        "ui.documents" => {
            if p.get("ask").and_then(Value::as_bool) == Some(false) && p.get("action").and_then(Value::as_str) == Some("close") {
                let force = p.get("force").and_then(Value::as_bool).unwrap_or(false);
                if let Err(e) = crate::documents::check_close_without_prompt(app, p.get("index"), force) {
                    return err(e);
                }
            }
            if let Some(action) = p.get("action").and_then(Value::as_str)
                && let Err(e) = crate::documents::check_new_or_switch(app, action, p.get("index"))
            {
                return err(e);
            }
            ok(crate::documents::control(app, p))
        }
        "ui.operations" => wrap(crate::operations::control(app, p)),
        "ui.home" => with(p, |q| ui_home(app, q)),
        "ui.set" => ui_set(app, p),
        "ui.view" => with(p, |q| ui_view(app, ctx, q)),
        "ui.camera" => wrap(camera(app, p)),
        "ui.palette" => ui_palette(app, p),
        "ui.start" => with(p, |q| ui_start(app, q)),
        "ui.move" => with(p, |q| ui_move(app, q)),
        "ui.click" => with(p, |q| ui_click(app, q)),
        "ui.drag" => with(p, |q| ui_drag(app, q)),
        "ui.editFeature" => with(p, |q| ui_edit_feature(app, q)),
        "ui.editFolder" => ui_edit_folder(app, p),
        "ui.selection" => ui_selection(app),
        "ui.triad" => ui_triad(app),
        "ui.dialogInput" => with(p, |q| ui_dialog_input(app, q)),
        "ui.handles" => with(p, |q: params::Handles| {
            // The handles drawn last frame (toolbar buttons `toolbar:<id>`, panels, browser rows…).
            let list = crate::scenario::handles(&q.prefix);
            ok(json!(list.into_iter().map(|(n, p)| json!({"name": n, "x": p.x, "y": p.y})).collect::<Vec<_>>()))
        }),
        "ui.pick" => wrap(crate::view_pick::pick_command(app, p)),
        "ui.at" => match params::At::parse(p) {
            Ok(at) => ui_at(app, at),
            Err(e) => err(e),
        },
        "ui.worldToScreen" => with(p, |q| ui_world_to_screen(app, q)),
        "ui.sketchToScreen" => with(p, |q| ui_sketch_to_screen(app, q)),
        "ui.scroll" => with(p, |q| ui_scroll(app, ctx, q)),
        "ui.key" => with(p, |q: params::KeyPress| {
            // The agent at work: its hidden pointer shows again (`agent_cursor`).
            app.agent.acted(app.now);
            let (key, modifiers, pressed) = (q.key.0, q.modifiers(), q.pressed);
            app.synthetic.push(egui::Event::ModifiersChanged(modifiers));
            if pressed != Some(false) {
                app.synthetic.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
            }
            if pressed != Some(true) {
                app.synthetic.push(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
            }
            if pressed.is_none() {
                app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            }
            ok(Value::Null)
        }),
        "ui.text" => with(p, |q: params::Text| {
            app.agent.acted(app.now);
            app.synthetic.push(egui::Event::Text(q.text));
            ok(Value::Null)
        }),
        "ui.icon_audit" => ui_icon_audit(app, p),
        "ui.menu" => match params::Menu::parse(p) {
            Ok(menu) => ui_menu(app, menu),
            Err(e) => err(e),
        },
        "ui.confirm" => with(p, |q| ui_confirm(app, q)),
        "ui.shortcut" => with(p, |q| ui_shortcut(app, q)),
        "ui.browser" => ui_browser(app),
        "ui.capture" => with(p, |q: params::Action| match q.action {
            Some(a) => match crate::browser::answer_capture(app, &a) {
                Ok(()) => ok(json!({"pending_moves": app.session.pending_moves.len()})),
                Err(e) => err(e),
            },
            None => ok(json!({"question": app.tree.capture_prompt, "pending_moves": app.session.pending_moves.len()})),
        }),
        "ui.recover" => match p.get("action").and_then(Value::as_str) {
            Some(_) if p.get("id").is_some_and(|v| !v.is_string()) => err("`id` must be a string (a design's `id` from `ui.inspect`'s `dialog`)"),
            Some(a) => match crate::recovery_ui::answer(app, a, p.get("id").and_then(Value::as_str)) {
                Ok(()) => ok(json!({"dialog": crate::recovery_ui::describe(app), "file_busy": app.file_load.busy()})),
                Err(e) => err(e),
            },
            None => ok(json!({"dialog": crate::recovery_ui::describe(app)})),
        },
        "ui.prefs" => wrap(crate::prefs::control(app, p)),
        "ui.agent_chat" => wrap(crate::agent_chat::control(app, ctx, p)),
        // The Assistant bridge for an external harness (#23624): the app's own methods, which the
        // chat's gate never lets the Assistant itself call, and no engine command.
        "assistant.list" => wrap(crate::agent_chat::bridge::list(app)),
        "assistant.read" => with(p, |q| wrap(crate::agent_chat::bridge::read(app, q))),
        "assistant.send" => with(p, |q| wrap(crate::agent_chat::bridge::send(app, ctx, q))),
        "assistant.stop" => with(p, |q| wrap(crate::agent_chat::bridge::stop(app, q))),
        "assistant.reset" => with(p, |q| wrap(crate::agent_chat::bridge::reset(app, q))),
        "ui.help" => with(p, |q| ui_help(app, ctx, q)),
        "ui.selectOther" => wrap(crate::select_other::control(app, p)),
        // (both answer that it is done: nothing of it waits for a weld's bead)
        "ui.menuPick" => with(p, |q: params::MenuPick| wrap(app.at_once(|app| crate::context_menu::pick(app, &q.item)))),
        "ui.rename" => with(p, |q: params::Rename| match app.at_once(|app| crate::context_menu::finish_rename(app, q.text.as_deref(), q.commit)) {
            Ok(()) => ok(json!({"done": true})),
            Err(e) => err(e),
        }),
        "ui.window" => with(p, |q: params::Action| match crate::titlebar::window_action(app, ctx, q.action.as_deref().unwrap_or("")) {
            Ok(()) => ok(json!({"custom_titlebar": app.custom_titlebar, "maximized": ctx.input(|i| i.viewport().maximized)})),
            Err(e) => err(e),
        }),
        "ui.resize" => wrap(solidcraft_control_egui::window::resize(ctx, p, crate::window_chrome::MIN_INNER_SIZE)),
        "ui.screenshot" => with(p, |q: params::Screenshot| match q.path.as_deref().map(vfs::check) {
            Some(Err(e)) => err(e),
            _ => Outcome::Screenshot { path: q.path },
        }),
        "ui.render" => with(p, |q| ui_render(app, q)),
        "app.quit" => with(p, |q| app_quit(app, ctx, q)),
        other => err(format!("unknown method `{other}`")),
    }
}

/// `ui.blur {radius_px?, surface_alpha?, fixture?}`: the blur harness and what it reports.
fn ui_blur(app: &mut SolveApp, ctx: &egui::Context, p: &Value) -> Outcome {
    // Internal rendering harness; deliberately no saved preference or product UI.
    let radius = if let Some(radius) = p.get("radius_px") {
        let Some(radius) = radius.as_f64().filter(|v| v.is_finite() && (0.0..=60.0).contains(v)) else {
            return err("radius_px must be finite and between 0 and 60");
        };
        Some(radius as f32)
    } else {
        None
    };
    let alpha = if let Some(alpha) = p.get("surface_alpha") {
        let alpha = if alpha.is_null() {
            None
        } else {
            let Some(alpha) = alpha.as_f64().filter(|v| v.is_finite() && (0.0..=1.0).contains(v)) else {
                return err("surface_alpha must be null or between 0 and 1");
            };
            Some((alpha * 255.0).round() as u8)
        };
        Some(alpha)
    } else {
        None
    };
    // Explicit, labelled evidence fixtures only. They can force a failure, never fake
    // real renderer support. All validation precedes mutation, including old fields.
    let fixture = if let Some(fixture) = p.get("fixture") {
        let Some(fixture) =
            fixture.as_str().filter(|s| matches!(*s, "clear" | "gpu-software" | "reduce-transparency" | "web-unsupported" | "guard-60"))
        else {
            return err("unknown blur evidence fixture");
        };
        Some(fixture)
    } else {
        None
    };
    if let Some(radius) = radius {
        if let Err(error) = app.blur.set_radius(radius) {
            return err(error);
        }
        app.blur_session.harness_radius = Some(radius);
        ctx.request_repaint();
    }
    if let Some(alpha) = alpha {
        app.blur.set_surface_alpha(alpha);
        ctx.request_repaint();
    }
    if let Some(fixture) = fixture {
        match fixture {
            "clear" => {
                app.blur_session.harness_unavailable = None;
                app.blur_session.harness_radius = None;
                app.blur_session.evidence_fixture = None;
            }
            "gpu-software" => {
                app.blur_session.harness_unavailable = Some("prefs.blur_software");
                app.blur_session.evidence_fixture = Some("gpu-software");
            }
            "reduce-transparency" => {
                app.blur_session.harness_unavailable = Some("prefs.blur_reduce_transparency");
                app.blur_session.evidence_fixture = Some("reduce-transparency");
            }
            "web-unsupported" => {
                app.blur_session.harness_unavailable = Some("prefs.blur_web");
                app.blur_session.evidence_fixture = Some("web-unsupported");
            }
            "guard-60" => {
                let radius = app.blur.radius();
                for _ in 0..60 {
                    app.blur_session.guard.observe(radius, 23.0, true);
                }
                app.blur_session.evidence_fixture = Some("guard-60");
            }
            _ => {}
        }
        ctx.request_repaint();
    }
    let availability = crate::prefs::blur_availability(app);
    let reason = crate::prefs::theme_option_reason(availability).map(|reason| app.tr_by_id(reason));
    ok(
        json!({"radius_px":app.blur.radius(), "max_radius_px":60, "capability":app.blur.capability_for(ctx.viewport_id()), "counters":app.blur.counters(),
            "available": availability == crate::theme_options::Availability::Available, "reason": reason,
            "evidence_fixture": app.blur_session.evidence_fixture,
            "guard": {"tier_cap": app.blur_session.guard.cap, "streak": app.blur_session.guard.streak,
                "notice": app.blur_session.guard.notice, "opted_out": app.blur_session.guard.opted_out}}),
    )
}

/// `ui.editFeature {feature}`: open a feature's edit dialog.
fn ui_edit_feature(app: &mut SolveApp, q: params::EditFeature) -> Outcome {
    let key = q.feature.key();
    let Some(id) = app.session.doc.find_feature(&key).map(|f| f.id) else { return err(format!("no feature `{key}`")) };
    app.edit_feature(id);
    let mut reply = started(app);
    if let Some(o) = reply.as_object_mut() {
        o.insert("marker".into(), json!(app.session.doc.marker));
    }
    ok(reply)
}

/// `ui.editFolder {folder}`: open a timeline folder's edit dialog, by id or name.
fn ui_edit_folder(app: &mut SolveApp, p: &Value) -> Outcome {
    let Some(id) = (match p.get("folder") {
        Some(Value::Number(n)) => n.as_u64().map(solidcraft_engine::doc::ids::ObjectId::numbered),
        Some(Value::String(x)) => app.session.doc.timeline_groups.iter().find(|group| group.name == *x).map(|group| group.id),
        _ => return err("`folder` must be a timeline folder id or name"),
    }) else {
        return err("no such timeline folder");
    };
    if let Err(why) = crate::hole_folder::open(app, id) {
        return err(why);
    }
    ok(started(app))
}

/// `ui.selection`: selection, dialog inputs, hover and drawn sketch dimensions.
fn ui_selection(app: &SolveApp) -> Outcome {
    ok(json!({
        "selection": app.session.selection,
        "all_bodies": app.session.all_bodies_selected(),
        "dialog": app.dialog.as_ref().map(|d| d.inputs.iter().map(|i| json!({"label": i.label, "items": i.items})).collect::<Vec<_>>()),
        "hover": app.viewport.hover,
        "dimensions": crate::dim_view::drawn().into_iter().map(|(id, p)| json!({"id": id, "x": p.x, "y": p.y})).collect::<Vec<_>>(),
        "shown_dimensions": crate::dim_view::model_drawn()
            .into_iter()
            .map(|(sketch, id, p)| json!({"sketch": sketch, "id": id, "x": p.x, "y": p.y}))
            .collect::<Vec<_>>(),
        "dimension_selected": crate::dim_view::selected(app),
        "dimension_editing": crate::dim_view::editing(),
    }))
}

/// `ui.palette {open?, text?}`: open the command palette (with `text` typed), or close it.
fn ui_palette(app: &mut SolveApp, p: &Value) -> Outcome {
    if p.get("open").and_then(Value::as_bool) == Some(false) {
        app.ui.palette_open = false;
        app.sbox.set_query(String::new());
    } else {
        app.start("ui.palette");
        if let Some(query) = p.get("text").and_then(Value::as_str) {
            app.sbox.set_query(crate::shortcut_box::bounded(query));
        }
    }
    ok(json!({"open": app.ui.palette_open, "text": app.sbox.text}))
}

/// `ui.icon_audit {reset?, stop?}`: the icons requested since the audit started.
fn ui_icon_audit(_app: &mut SolveApp, p: &Value) -> Outcome {
    let b = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
    if b("reset") {
        crate::icon_svg::audit::start();
    }
    let requested = crate::icon_svg::audit::take();
    if b("stop") {
        crate::icon_svg::audit::stop();
    }
    ok(json!({"requested": requested}))
}

/// `ui.gpu_fixture {action}`, for tests of a lost graphics device: `lose_device` reports the
/// window's device lost on the next frame, as its lost callback reports a driver reset; `state` says how many lost
/// devices this session replaced, whether it now draws on the software renderer, and whether the
/// 3D view's pipelines took the model scene.
fn ui_gpu_fixture(app: &mut SolveApp, p: &Value) -> Outcome {
    match p.get("action").and_then(Value::as_str) {
        Some("lose_device") => {
            app.graphics.lose_device = true;
            ok(json!({"asked": true}))
        }
        Some("state") => ok(json!({
            "replaced": app.graphics.replaced,
            "software": app.graphics.software,
            "losing": app.graphics.lose_device,
            "preparing": app.viewport.gpu_preparing,
            // The view built its model scene and the 3D view's pipelines took it to draw.
            "drawing": app.viewport.key != 0 && app.viewport.slot.lock().is_ok_and(|slot| slot.is_none()),
        })),
        _ => err("ui.gpu_fixture: `action` is `lose_device` or `state`"),
    }
}

/// `ui.triad`: screen points of a clicked drawn point's arrows (sketch_move_classic only).
fn ui_triad(app: &SolveApp) -> Outcome {
    let Some(rect) = app.viewport.rect else { return err("no viewport") };
    let proj = crate::viewport::projection(app, rect);
    ok(json!(crate::sketch3d::handle_points(app, &proj).into_iter().map(|(n, p)| json!({"handle": n, "x": p.x, "y": p.y})).collect::<Vec<_>>()))
}

/// `ui.confirm {accept?}`: the Delete confirmation.
fn ui_confirm(app: &mut SolveApp, q: params::Confirm) -> Outcome {
    let Some(a) = q.accept else {
        return ok(json!({"pending": app.menu.confirm.as_ref().filter(|c| c.session == app.session.uid).map(|c| c.report.clone())}));
    };
    if crate::delete::confirm(app, a) { ok(json!({"accepted": a})) } else { err("nothing is waiting for a confirmation") }
}

/// `ui.shortcut {command, key?, slot?, replace?}`: a command's keys, or bind one.
fn ui_shortcut(app: &mut SolveApp, q: params::Shortcut) -> Outcome {
    let id = q.command.as_str();
    let slot = q.slot.map(|n| usize::try_from(n).unwrap_or(usize::MAX));
    if let Some(k) = &q.key
        && let Err(e) = crate::keymap::bind_at(app, id, slot, k, q.replace)
    {
        return err(e);
    }
    ok(json!({"command": id, "key": crate::keymap::effective(app, id), "keys": crate::keymap::keys(app, id)}))
}

/// `ui.browser`: the browser rows drawn last frame and what is picked.
fn ui_browser(app: &SolveApp) -> Outcome {
    ok(json!({
        "occurrences": crate::browser::drawn_occurrences().iter().map(|(path, label, r, open)| json!({"path": path, "label": label, "y": r.center().y, "open": open})).collect::<Vec<_>>(),
        "rows": crate::browser::drawn_rows().iter().map(|(label, r, _, open)| json!({"label": label, "y": r.center().y, "open": open})).collect::<Vec<_>>(),
        "selection": app.session.selection,
        "all_bodies": app.session.all_bodies_selected(),
        "picked_components": app.tree.picked_components,
    }))
}

/// `ui.workspace {workspace?}`: enter a built-in or plugin workspace; returns the one shown.
fn ui_workspace(app: &mut SolveApp, q: params::WorkspaceParams) -> Outcome {
    if let Some(w) = q.workspace
        && let Err(e) = crate::workspace::enter(app, &w)
    {
        return err(e);
    }
    ok(json!({"workspace":crate::workspace::current_workspace(app)}))
}

/// `ui.agent_cursor {show?, speed?, follow_camera?}`: the agent cursor's settings.
fn ui_agent_cursor(app: &mut SolveApp, p: &Value) -> Outcome {
    let mut s = app.ui.agent_cursor;
    if let Some(v) = p.get("show").and_then(Value::as_bool) {
        s.show = v;
    }
    if let Some(v) = p.get("follow_camera").and_then(Value::as_bool) {
        s.follow_camera = v;
    }
    if let Some(v) = p.get("speed") {
        match crate::agent_cursor::Speed::from_value(v) {
            Some(sp) => s.speed = sp,
            None => return err("speed must be a number from 1 to 5, or \"instant\""),
        }
    }
    app.ui.agent_cursor = s;
    ok(json!(app.ui.agent_cursor))
}

/// `ui.inspect`: UI state, viewport rect, camera, tool and dialog.
fn ui_inspect(app: &SolveApp) -> Outcome {
    ok(json!({
        "forms_prototype": crate::forms_prototype::inspect(app),
        "render": crate::render_workspace::inspect_state(app),
        "sheet_page": crate::drawing_sheet_page::inspect(app),
        "ui": ui_state(app),
        "visibility": app.session.visibility,
        "viewport": app.viewport.rect.map(|r| json!([r.left(), r.top(), r.width(), r.height()])),
        "camera": app.cam.captured(),
        "tool": app.tool.as_ref().map(|t| t.cmd),
        "dialog": dialog_state(app),
        "windows": open_windows(app),
        "status": app.status.as_ref().map(|(text, _, error)| json!({"text": text, "error": error})),
        "hover": app.viewport.hover,
        "snap_points": crate::snap_wake::inspect(app),
        "renderer": if app.viewport.gpu.is_some() { "gpu" } else { "cpu" },
        "frame_ms": app.frame_ms,
        "draw": app.viewport.draw_stats.as_ref().and_then(|s| s.lock().ok().map(|d| json!({
            "draw_calls": d.draw_calls, "triangles": d.triangles, "line_segments": d.line_segments, "supersampled": d.supersampled,
            "gpu": d.gpu.map(|g| json!({
                "span_us": g.span_us, "slowest": g.slowest, "slowest_us": g.slowest_us, "passes": g.passes,
                "each": g.passes().iter().map(|(label, us)| json!({"pass": label, "us": us})).collect::<Vec<_>>(),
            })),
        }))),
        "adapter": app.viewport.adapter,
        "file_busy": app.file_load.busy(),
        "file_picker_busy": app.file_picker_busy(),
        "file_dialog_open": app.file_picker_busy(),
        "build_ms": app.viewport.build_ms,
        "display_lod": app.viewport.lod.lock().map(|l| serde_json::to_value(&l.stats).unwrap_or_default()).unwrap_or_default(),
        "view_work": crate::view_work::inspect(app),
        "preview": {"active": app.preview.active, "busy": app.preview.busy, "error": app.preview.error, "ms": app.preview.ms, "replaced": app.preview.replaced},
        "home": app.home.open,
        "recent_thumbnails_ready": app.home.ready_recents(),
        "sample_thumbnails_ready": app.home.ready_samples(),
        "documents": app.docs.count(),
        "quit_requested": app.quit_requested,
        "quitting": app.docs.quitting.is_some(),
    }))
}

/// `ui.file {path, insert?, units?}`: open or insert a file through the file loader.
fn ui_file(app: &mut SolveApp, q: params::File) -> Outcome {
    // ui.file is an interactive UI action; engine doc.open remains programmatic.
    if !q.insert && crate::plugin_menu::offer_import(app, &q.path) {
        return ok(json!({"busy": app.file_load.busy()}));
    }
    // A control call never meets the unit dialog an STL or OBJ file asks a person: it names
    // `units` itself, or the file is in millimetres.
    let kind = if q.insert { crate::file_load::Kind::Insert } else { crate::file_load::Kind::Open };
    let mut request = crate::file_load::Request::new(&q.path, kind);
    if let Some(units) = q.units {
        request.options.insert("units".into(), units);
    }
    let _ = crate::file_load::begin_request(app, request);
    ok(json!({"busy": app.file_load.busy()}))
}

/// `ui.home {open?, sample?}`: the Home page.
fn ui_home(app: &mut SolveApp, q: params::Home) -> Outcome {
    // The index is checked before anything changes: `open_sample` drops an index that names
    // no sample and says nothing, so the request would look like it had worked (#9087).
    let sample = match q.sample {
        Some(sample) => {
            let count = solidcraft_engine::sample::samples().len();
            let Some(index) = sample.as_i64() else {
                return err(format!("`sample` must be an index from 0 to {}", count - 1));
            };
            if !(0..count as i64).contains(&index) {
                return err(format!("`sample` must be an index from 0 to {}, not {index}", count - 1));
            }
            Some(index as usize)
        }
        None => None,
    };
    match q.open {
        Some(true) => {
            let rev = app.session.revision;
            app.home.show(rev);
            crate::panel_runtime::hide_app_host(app);
        }
        Some(false) => app.home.open = false,
        None => {}
    }
    if let Some(index) = sample {
        crate::home::open_sample(app, index);
    }
    ok(json!({"open": app.home.open, "recent": app.home.recent}))
}

/// Visibility lists name sets of items; order and repeated items do not change the view.
fn same_visibility(a: &solidcraft_engine::Visibility, b: &solidcraft_engine::Visibility) -> bool {
    fn same_items<T: Ord>(a: &[T], b: &[T]) -> bool {
        a.iter().collect::<std::collections::BTreeSet<_>>() == b.iter().collect()
    }
    a == b
        || (a.origin_hidden == b.origin_hidden
            && same_items(&a.hidden_bodies, &b.hidden_bodies)
            && same_items(&a.hidden_occurrences, &b.hidden_occurrences)
            && same_items(&a.hidden_origin, &b.hidden_origin)
            && same_items(&a.hidden_sketches, &b.hidden_sketches)
            && a.hidden_sketch_copies == b.hidden_sketch_copies
            && same_items(&a.shown_sketches, &b.shown_sketches)
            && same_items(&a.hidden_joints, &b.hidden_joints)
            && same_items(&a.hidden_joint_origins, &b.hidden_joint_origins)
            && same_items(&a.shown_component_origins, &b.shown_component_origins)
            && same_items(&a.hidden_profiles, &b.hidden_profiles)
            && same_items(&a.shown_dimensions, &b.shown_dimensions)
            && same_items(&a.locked_bodies, &b.locked_bodies)
            && same_items(&a.hidden_folders, &b.hidden_folders)
            && a.opacity == b.opacity)
}

/// `ui.set {...UiState fields}`: UI state and what is hidden.
fn ui_set(app: &mut SolveApp, p: &Value) -> Outcome {
    // What is hidden lives in the session (`browser.visibility`); `ui.set` still sets it.
    const VIS: [(&str, &str); 10] = [
        ("hiddenBodies", "hidden_bodies"),
        ("hiddenOrigin", "hidden_origin"),
        ("hiddenSketches", "hidden_sketches"),
        ("shownSketches", "shown_sketches"),
        ("hiddenJoints", "hidden_joints"),
        ("hiddenJointOrigins", "hidden_joint_origins"),
        ("hiddenProfiles", "hidden_profiles"),
        ("shownDims", "shown_dimensions"),
        ("lockedBodies", "locked_bodies"),
        ("hiddenFolders", "hidden_folders"),
    ];
    let mut cur = serde_json::to_value(&app.ui).unwrap_or(json!({}));
    let mut vis = serde_json::to_value(&app.session.visibility).unwrap_or(json!({}));
    let mut sketches = None;
    let mut wrong_flag = None;
    if let (Some(o), Some(vo), Some(src)) = (cur.as_object_mut(), vis.as_object_mut(), p.as_object()) {
        for (k, v) in src {
            let shown = |v: &Value| v.as_bool().map(|b| json!(!b)).unwrap_or_else(|| v.clone());
            match (VIS.iter().find(|(camel, _)| camel == k), k.as_str()) {
                (Some((_, snake)), _) => vo.insert(snake.to_string(), v.clone()),
                (None, "showOrigin") => vo.insert("origin_hidden".into(), shown(v)),
                // The older flags, read below: true or false, as the fields they were.
                (None, "pickBodies" | "pickComponents") => {
                    if !v.is_boolean() {
                        wrong_flag = Some(format!("`{k}` must be true or false"));
                    }
                    None
                }
                (None, "showSketches") => {
                    sketches = Some(v.as_bool().ok_or_else(|| "`showSketches` must be true or false".to_string()));
                    None
                }
                _ => o.insert(k.clone(), v.clone()),
            };
        }
        // The older flags are each about one mode (#4255): true picks it, components before bodies, and
        // false goes back to Faces & edges from its own mode. A `pickMode` beside them wins.
        if !src.contains_key("pickMode") {
            let flag = |name: &str| src.get(name).and_then(Value::as_bool);
            let now = o.get("pickMode").and_then(Value::as_str).unwrap_or_default();
            let mode = match (flag("pickComponents"), flag("pickBodies")) {
                (Some(true), _) => Some("parts"),
                (_, Some(true)) => Some("bodies"),
                (Some(false), _) if now == "parts" => Some("faces"),
                (_, Some(false)) if now == "bodies" => Some("faces"),
                _ => None,
            };
            if let Some(mode) = mode {
                o.insert("pickMode".into(), json!(mode));
            }
        }
    }
    if let Some(e) = wrong_flag {
        return err(e);
    }
    let sketches = match sketches.transpose() {
        Ok(s) => s,
        Err(e) => return err(e),
    };
    match (serde_json::from_value::<crate::UiState>(cur), serde_json::from_value::<solidcraft_engine::Visibility>(vis)) {
        (Ok(mut u), Ok(mut v)) => {
            if let Some(shown) = sketches {
                v.hidden_folders.retain(|k| k != SKETCHES_FOLDER);
                if !shown {
                    v.hidden_folders.push(SKETCHES_FOLDER.to_string());
                }
            }
            let destination = if crate::workspace::drawing_tab(&u.tab) {
                "drawing"
            } else if crate::workspace::render_tab(&u.tab) {
                "render"
            } else {
                "design"
            };
            if destination != crate::workspace::current_workspace(app)
                && let Err(error) = crate::workspace::enter(app, destination)
            {
                return err(error);
            }
            u.keep_session_only(&app.ui);
            app.ui = u;
            if !same_visibility(&v, &app.session.visibility) {
                crate::control_joint_drive::discard(app);
            }
            app.session.visibility = v;
            ok(ui_state(app))
        }
        (Err(e), _) | (_, Err(e)) => err(e),
    }
}

/// `ui.view {view, animate?}`: a standard view, snapped or animated.
fn ui_view(app: &mut SolveApp, ctx: &egui::Context, q: params::View) -> Outcome {
    let v = q.view.as_str();
    if crate::drawing_workspace::active(app) {
        if crate::dialogs_sheet::flat_active(app) && matches!(v, "fit" | "home") {
            app.flat_view.fitted = false;
            return ok(json!({"flat_pattern":true,"fitted":false}));
        }
        match v {
            "fit" | "home" => crate::drawing_sheet_page::fit(app),
            "actual_size" => crate::drawing_sheet_page::actual_size(app, ctx),
            _ => return err(format!("unknown drawing view `{v}`")),
        };
        return ok(json!({"sheet_page": true}));
    }
    // A name it doesn't know is refused before the view changes at all.
    if v != "fit" && v != "home" && StandardView::parse(v).is_none() {
        return err(format!("unknown view `{v}`"));
    }
    app.viewport.orbit_free = None;
    if q.animate {
        app.animate_view(v);
        return ok(json!({ "animating": true, "to": app.cam_anim.map(|a| a.to) }));
    }
    app.cancel_view_animation();
    match v {
        "fit" => app.fit_view(),
        // The design's own Home view as it was set (#19972), else the iso view fitted.
        "home" => match solidcraft_engine::view::home_view(&app.session) {
            Some(home) => app.cam = home,
            None => {
                app.cam.set_view(StandardView::Iso);
                app.fit_view();
            }
        },
        v => {
            if let Some(sv) = StandardView::parse(v) {
                app.cam.set_view(sv);
            }
        }
    }
    ok(json!(app.cam.captured()))
}

/// `ui.start {command, params?}`: like clicking the toolbar button. `params`: what the dialog
/// opens on (joint.drive, motion.study, plugin.edit). Refused: nothing starts, or the dialog closes.
fn ui_start(app: &mut SolveApp, q: params::Start) -> Outcome {
    let id = q.command.as_str();
    if id == "plugin.edit" {
        let p: solidcraft_engine::schema::plugin::EditParams = match serde_json::from_value(q.params) {
            Ok(p) => p,
            Err(e) => return err(e.to_string()),
        };
        return match crate::plugin_menu::open_form(app, &p.plugin, &p.entry, &p.params) {
            Ok(()) => {
                let mut reply = started(app);
                reply["plugin_form"] = json!({"plugin":p.plugin,"entry":p.entry});
                ok(reply)
            }
            Err(e) => err(e),
        };
    }
    let preset = match (id, q.params) {
        (_, Value::Null) => None,
        ("joint.drive" | "motion.study", params) => Some(params),
        ("solid.extrude" | "solid.revolve", params) => return start_on_sketch(app, id, &params),
        _ => {
            return err(format!(
                "`{id}` takes no ui.start params yet (joint.drive takes joint, values; motion.study takes study; solid.extrude and solid.revolve take sketch)"
            ));
        }
    };
    app.start(id);
    let Some(params) = preset else { return ok(started(app)) };
    let set = if id == "motion.study" {
        let Some(crate::dialogs::Kind::Motion(k)) = app.dialog.as_mut().map(|d| &mut d.kind) else {
            return err("Motion Study did not open");
        };
        crate::dialogs_motion::preset(&app.session, k, &params)
    } else {
        if app.tree.capture_prompt.is_some() {
            return err("Drive Joints waits for the Capture Position question (ui.capture)");
        }
        let Some(crate::dialogs::Kind::Assembly(k)) = app.dialog.as_mut().map(|d| &mut d.kind) else {
            let why = app.status.as_ref().filter(|s| s.2).map(|s| s.0.clone());
            return err(why.unwrap_or_else(|| "Drive Joints did not open".into()));
        };
        crate::dialogs_assembly::preset(&app.session, k, &params)
    };
    if let Err(e) = set {
        crate::dialogs::cancel(app);
        return err(e);
    }
    ok(started(app))
}

/// `ui.start {command: "solid.extrude" | "solid.revolve", params: {sketch}}`: what Extrude and
/// Revolve on a sketch's menu in the history tree do (#6940). The sketch, by id or name, starts
/// with its profiles picked and stays shown while the dialog is open, even when an earlier
/// feature uses it.
fn start_on_sketch(app: &mut SolveApp, id: &str, params: &Value) -> Outcome {
    let Some(o) = params.as_object() else { return err("params must be an object: {sketch}") };
    if let Some(key) = o.keys().find(|k| k.as_str() != "sketch") {
        return err(format!("unknown param `{key}` ({id} takes sketch)"));
    }
    let key = match o.get("sketch") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(name)) => name.clone(),
        _ => return err("`sketch` must be a sketch id or name"),
    };
    let sketch = app.session.doc.find_feature(&key).filter(|f| matches!(f.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. }));
    let Some(sketch) = sketch.map(|f| f.id) else { return err(format!("no sketch `{key}`")) };
    crate::dialogs::start_from_sketch(app, id, sketch);
    ok(started(app))
}

/// `ui.move {x, y, shift?, ctrl?, alt?, cmd?}`: the pointer moves, with those keys held.
fn ui_move(app: &mut SolveApp, q: params::Move) -> Outcome {
    app.synthetic.push(egui::Event::ModifiersChanged(q.mods.held()));
    app.synthetic.push(egui::Event::PointerMoved(q.at.0));
    ok(Value::Null)
}

/// `ui.click {x, y, button?, shift?, ctrl?, alt?, double?}`: a click there.
fn ui_click(app: &mut SolveApp, q: params::Click) -> Outcome {
    let (pos, button, modifiers) = (q.at.0, q.button.egui(), q.mods.press());
    app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    app.synthetic.push(egui::Event::PointerMoved(pos));
    // `double: true` sends two clicks. Their events reach egui one a frame, on queued input's own 60 Hz
    // clock (`synthetic_input`), so egui reads them as a double-click however slowly the window draws.
    for _ in 0..if q.double { 2 } else { 1 } {
        app.synthetic.push(egui::Event::PointerButton { pos, button, pressed: true, modifiers });
        app.synthetic.push(egui::Event::PointerButton { pos, button, pressed: false, modifiers });
    }
    ok(Value::Null)
}

/// `ui.drag {x0, y0, x1, y1, button?, steps?, hold?, hold_end?, via?}`: press, move, release.
fn ui_drag(app: &mut SolveApp, q: params::Drag) -> Outcome {
    let (button, modifiers) = (q.button.egui(), q.mods.press());
    let (a, z) = (egui::pos2(q.x0 as f32, q.y0 as f32), egui::pos2(q.x1 as f32, q.y1 as f32));
    // Positioning precedes the press by a frame: it is not a modifier-only gesture.
    app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    app.synthetic.push(egui::Event::PointerMoved(a));
    app.synthetic.push(egui::Event::PointerButton { pos: a, button, pressed: true, modifiers });
    // `chord`: a second button held down with the first for the whole drag (CATIA's middle
    // plus a side button, which turns the view). `chord_tap`: the same button pressed and
    // let go at once, which changes gear to zoom while the first button stays down.
    let chord = q.chord_tap.or(q.chord).map(params::Button::egui);
    if let Some(side) = chord {
        app.synthetic.push(egui::Event::PointerButton { pos: a, button: side, pressed: true, modifiers });
        if q.chord_tap.is_some() {
            app.synthetic.push(egui::Event::PointerButton { pos: a, button: side, pressed: false, modifiers });
        }
    }
    // `hold`: frames to keep the button down before moving (press-and-hold).
    for _ in 0..q.hold.clamp(0.0, 600.0) as usize {
        app.synthetic.push(egui::Event::PointerMoved(a));
    }
    let steps = q.steps.clamp(1.0, 200.0) as usize;
    // `via`: [[x, y], ...] the pointer passes through on its way (a lasso's loop, #4376).
    let via: Vec<egui::Pos2> = q
        .via
        .iter()
        .take(500)
        .filter_map(|q| Some(egui::pos2(q.get(0)?.as_f64()? as f32, q.get(1)?.as_f64()? as f32)))
        .filter(|q| q.is_finite())
        .collect();
    let mut from = a;
    for to in via.into_iter().chain([z]) {
        for k in 1..=steps {
            app.synthetic.push(egui::Event::PointerMoved(from + (to - from) * (k as f32 / steps as f32)));
        }
        from = to;
    }
    // `hold_end`: frames to keep the button down at the end (to look at a drag's snap).
    for _ in 0..q.hold_end.clamp(0.0, 600.0) as usize {
        app.synthetic.push(egui::Event::PointerMoved(z));
    }
    // A held side button is let go before the first one, as a hand would.
    if let Some(side) = chord.filter(|_| q.chord_tap.is_none()) {
        app.synthetic.push(egui::Event::PointerButton { pos: z, button: side, pressed: false, modifiers });
    }
    app.synthetic.push(egui::Event::PointerButton { pos: z, button, pressed: false, modifiers });
    ok(Value::Null)
}

/// `ui.dialogInput {index}`: the selection input picks go to.
fn ui_dialog_input(app: &mut SolveApp, q: params::DialogInput) -> Outcome {
    // What clicking a selection input's chip does: make it the one picks go to.
    let i = q.index;
    match app.dialog.as_mut() {
        Some(d) if i < d.inputs.len() => {
            d.active = i;
            ok(json!({"label": d.inputs.get(i).map(|x| x.label)}))
        }
        _ => err("no dialog input with that index"),
    }
}

/// `ui.at {…}`: the screen point of a row, handle, dimension or model point.
fn ui_at(app: &mut SolveApp, at: params::At) -> Outcome {
    use params::At;
    let shown = |found: Option<egui::Pos2>, what: String| match found {
        Some(q) => ok(json!([q.x, q.y])),
        None => err(what),
    };
    let world = match at {
        At::Occurrence { key, control } => {
            return shown(crate::scenario::handle_at(&format!("{control}:occurrence:{key}")), "occurrence row or control is not shown".into());
        }
        At::Handle(h) => return shown(crate::scenario::handle_at(&h), format!("handle {h} is not shown")),
        At::Browser { label, chevron } => {
            let rows = crate::browser::drawn_rows();
            let row = rows.iter().find(|r| r.0 == label);
            let found = if chevron { row.and_then(|r| r.2.map(|f| f.center())) } else { row.map(|r| r.1.left_center() + egui::vec2(120.0, 0.0)) };
            return shown(found, format!("no browser row `{label}`{} on screen", if chevron { " with a fold arrow" } else { "" }));
        }
        At::Dimension(d) => return shown(crate::dim_view::text_at(&d), format!("dimension {d} is not shown")),
        At::World(w) => Some(w),
        At::Sketch(s) => {
            let st = crate::open_meshing::session_world(&app.session);
            app.session.active_sketch.and_then(|id| st.sketch(id)).map(|ss| ss.plane.to_world(s))
        }
        At::Plane(n) => {
            let Some(rect) = app.viewport.rect else { return err("no viewport") };
            crate::viewport::origin_plane_target(app, &crate::viewport::projection(app, rect), &n)
        }
        At::Axis(n) => {
            let size = crate::viewport::origin_axis_size_at(app, cad_values::Vec3::ZERO);
            crate::viewport::origin_axes(app).into_iter().find(|(name, _)| *name == n).map(|(_, d)| d * (size * 0.8))
        }
        At::Gizmo { name, by, turn } => crate::gizmo::handle_point(&name, by, turn),
    };
    let Some(rect) = app.viewport.rect else { return err("no viewport") };
    let proj = crate::viewport::projection(app, rect);
    shown(world.and_then(|w| proj.to_screen(w)), "not on screen".into())
}

/// `ui.worldToScreen {points}`: screen points of world points.
fn ui_world_to_screen(app: &mut SolveApp, q: params::Points<[f64; 3]>) -> Outcome {
    let Some(rect) = app.viewport.rect else { return err("no viewport") };
    let proj = crate::viewport::projection(app, rect);
    let pts: Vec<Value> =
        q.points.iter().map(|&[x, y, z]| proj.to_screen(cad_values::Vec3::new(x, y, z)).map_or(Value::Null, |q| json!([q.x, q.y]))).collect();
    ok(json!(pts))
}

/// `ui.sketchToScreen {points}`: screen points of active-sketch coordinates.
fn ui_sketch_to_screen(app: &mut SolveApp, q: params::Points<[f64; 2]>) -> Outcome {
    // Screen points of active-sketch coordinates (for driving sketch interaction).
    let st = crate::open_meshing::session_world(&app.session);
    let (Some(rect), Some(ss)) = (app.viewport.rect, app.session.active_sketch.and_then(|s| st.sketch(s))) else {
        return err("no active sketch in a drawn viewport");
    };
    let proj = crate::viewport::projection(app, rect);
    let pts: Vec<Value> = q
        .points
        .iter()
        .map(|&[x, y]| proj.to_screen(ss.plane.to_world(cad_values::Vec2::new(x, y))).map_or(Value::Null, |p| json!([p.x, p.y])))
        .collect();
    ok(json!(pts))
}

/// `ui.scroll {x, y, delta?, ctrl?, unit?}`: mouse-wheel input.
fn ui_scroll(app: &mut SolveApp, ctx: &egui::Context, q: params::Scroll) -> Outcome {
    // Mouse-wheel semantics (lines): zooms regardless of the trackpad pan
    // preference, so scripts and agents keep working. Trackpads report points.
    // `ctrl: true` replays a Ctrl+wheel pinch in points (#8480). An explicit `unit`
    // overrides that choice; without ctrl the default remains a line wheel.
    let speed = ctx.options(|o| o.input_options.line_scroll_speed).max(1.0);
    let ctrl = q.ctrl.unwrap_or(false);
    let unit = match q.unit.as_ref() {
        Some(Value::String(unit)) if unit == "point" => egui::MouseWheelUnit::Point,
        Some(Value::String(unit)) if unit == "line" => egui::MouseWheelUnit::Line,
        Some(_) => return err("`unit` must be point or line"),
        None if ctrl => egui::MouseWheelUnit::Point,
        None => egui::MouseWheelUnit::Line,
    };
    let delta = match unit {
        // A point wheel reaches the app as points; a line wheel is scaled up by the
        // line scroll speed, so divide it out and both land on the same points.
        egui::MouseWheelUnit::Line => q.delta / f64::from(speed),
        _ => q.delta,
    };
    let (at, delta) = (q.at.0, delta as f32);
    if !delta.is_finite() {
        return err("x, y and delta must fit finite screen coordinates");
    }
    let mut modifiers = if ctrl { egui::Modifiers::CTRL } else { Default::default() };
    modifiers.alt = q.alt.unwrap_or(false);
    let explicit = q.ctrl.is_some() || q.alt.is_some();
    app.synthetic.push(egui::Event::PointerMoved(at));
    if explicit {
        app.synthetic.push(egui::Event::ModifiersChanged(modifiers));
    }
    app.synthetic.push(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Unknown,
        unit,
        delta: egui::vec2(0.0, delta),
        modifiers,
        phase: egui::TouchPhase::Move,
    });
    if explicit && !q.hold_modifiers {
        app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    }
    ok(Value::Null)
}

/// `ui.menu {x?, y?, target?, close?}`: the context menu.
fn ui_menu(app: &mut SolveApp, menu: params::Menu) -> Outcome {
    match menu {
        params::Menu::Close => {
            crate::context_menu::close(app);
            ok(json!({"open": false}))
        }
        params::Menu::Open { at, target, pen } => {
            // A right-click opens a menu only on something that is there.
            if let Err(e) = crate::context_menu::check_target(app, &target) {
                return err(e);
            }
            crate::context_menu::request_open(app, at.0, target, pen);
            ok(json!({"pending": true}))
        }
        params::Menu::Describe => ok(crate::context_menu::describe(app)),
    }
}

/// `ui.help {item?}`: the Help menu; the version and diagnostics.
fn ui_help(app: &mut SolveApp, ctx: &egui::Context, q: params::Help) -> Outcome {
    // The Help menu's items (the macOS menu bar sends the same); none only reports.
    const ITEMS: [&str; 8] = ["about", "updates", "shortcuts", "report", "crashes", "docs", "messages", "install_cli"];
    match q.item.as_deref() {
        Some(i) if !ITEMS.contains(&i) => return err(format!("unknown help item `{i}` ({})", ITEMS.join(", "))),
        Some(i) => crate::help::run(app, ctx, i),
        None => {}
    }
    ok(
        json!({"diagnostics": crate::help::diagnostics(app), "version": crate::help::VERSION, "commit": crate::help::commit(), "built": crate::help::build_date()}),
    )
}

/// `ui.render`: a model render of the active view.
fn ui_render(app: &mut SolveApp, q: params::Render) -> Outcome {
    model_render(app, q).draw(&app.session)
}

/// A `ui.render` as the window shows the design now: its look and camera, taken on the window's
/// thread, and what the request asks for. It draws the design it is given: the window's own, or
/// a copy of it beside the window ([`ui_render_beside`]).
struct ModelRender {
    look: ViewLook,
    cam: Camera,
    q: params::Render,
}

impl ModelRender {
    fn draw(mut self, session: &solidcraft_engine::Session) -> Outcome {
        // A path outside the request's folders is refused before anything is drawn.
        if let Some(Err(e)) = self.q.path.as_deref().map(vfs::check) {
            return err(e);
        }
        // Bodies this picture hides, isolates or fades: drawn from a copy, the design and its
        // undo history stay as they are.
        let shown = match solidcraft_engine::view::picture_shown(session, &self.q.shown()) {
            Ok(shown) => shown,
            Err(e) => return err(e.to_string()),
        };
        let session = shown.as_ref().unwrap_or(session);
        if self.q.fit == Some(true) {
            match solidcraft_engine::view::picture_fit(session, self.cam) {
                Ok(cam) => self.cam = cam,
                Err(e) => return err(e.to_string()),
            }
        }
        let scene = match self.look.scene(session, &self.cam) {
            Ok(scene) => scene,
            Err(e) => return err(e),
        };
        render_model(session, &self.cam, scene, self.q)
    }
}

/// The active design's [`ModelRender`].
fn model_render(app: &SolveApp, q: params::Render) -> ModelRender {
    // As the window shows it (`view_scene`). The grid and the axes as the window shows
    // them, unless the request says: `grid` and `axes` leave them out or put them in.
    // The same clamp `render_model` uses for the picture, so minor lines fade on that height.
    let shown = window_guides(app);
    let guides = solidcraft_engine::view::Guides {
        grid: q.grid.unwrap_or(shown.grid),
        axes: q.axes.unwrap_or(shown.axes),
        viewport_height_px: q.height.clamp(16.0, 8192.0) as u32,
        ladder: shown.ladder,
    };
    let mut look = ViewLook::of(app, guides);
    look.threads = q.threads.unwrap_or(true);
    ModelRender { look, cam: app.cam, q }
}

/// A background design tab's [`ModelRender`].
fn model_render_for(session: &solidcraft_engine::Session, cam: &Camera, bg: &BackgroundContext<'_>, q: params::Render) -> ModelRender {
    // The same clamp `render_model` uses for the picture, so minor lines fade on that height.
    let guides = solidcraft_engine::view::Guides {
        grid: q.grid.unwrap_or(session.active_sketch.is_some() || bg.show_grid),
        axes: q.axes.unwrap_or_else(|| origin_shown_for(session, bg.preferences)),
        viewport_height_px: q.height.clamp(16.0, 8192.0) as u32,
        ladder: crate::prefs::grid_ladder(bg.preferences, &session.doc.units),
    };
    let mut look = ViewLook::of_tab(session, bg.preferences, bg.viewport_dark, guides);
    look.threads = q.threads.unwrap_or(true);
    ModelRender { look, cam: *cam, q }
}

/// A `ui.render` to draw on a worker beside the window (`control_job`): drawn as the window
/// would draw it, from a copy of the design that shows what the view shows, in the request's
/// folders.
pub(crate) struct RenderBeside {
    render: ModelRender,
    copy: solidcraft_engine::Session,
    scope: Option<vfs::PathScope>,
}

impl RenderBeside {
    /// Whether it writes a file (its `path`).
    pub(crate) fn writes_file(&self) -> bool {
        self.render.q.path.is_some()
    }

    /// The request's folders, which the worker draws in.
    pub(crate) fn take_scope(&mut self) -> Option<vfs::PathScope> {
        self.scope.take()
    }

    /// Draw it: the reply the window gives drawing it itself.
    pub(crate) fn draw(self) -> Option<Value> {
        match self.render.draw(&self.copy) {
            Outcome::Done(reply) => Some(reply),
            Outcome::Screenshot { .. } | Outcome::Deferred => None,
        }
    }
}

/// The active design's `ui.render` for `req`, to draw beside the window ([`RenderBeside`]).
/// `None`: it is drawn here, as before ([`render_beside`]).
pub(crate) fn ui_render_beside(app: &mut SolveApp, req: &ControlRequest) -> Option<RenderBeside> {
    let (q, scope) = render_beside(&mut app.session, req)?;
    Some(RenderBeside { render: model_render(app, q), copy: drawn_copy(&app.session), scope })
}

/// A background design tab's `ui.render` for `req`, to draw beside the window.
pub(crate) fn ui_render_beside_tab(slot: &mut crate::documents::DocSlot, bg: &BackgroundContext<'_>, req: &ControlRequest) -> Option<RenderBeside> {
    let (q, scope) = render_beside(&mut slot.session, req)?;
    Some(RenderBeside { render: model_render_for(&slot.session, &slot.cam, bg, q), copy: drawn_copy(&slot.session), scope })
}

/// Whether `req`, a `ui.render` of `session`, can be drawn beside the window: its parameters and
/// folders are read, and the design reads as here, every feature checked. The checks that have
/// ended are settled now; while one still runs, or with a Thickness analysis shown (the window's
/// thread shows only the values already measured, a worker would measure the rest), it is drawn
/// here, as before.
fn render_beside(session: &mut solidcraft_engine::Session, req: &ControlRequest) -> Option<(params::Render, Option<vfs::PathScope>)> {
    if req.method != "ui.render" {
        return None;
    }
    let q: params::Render = params::parse(&req.params).ok()?;
    let scope = request_scope_for_control(session, req).ok()?;
    session.settle_feature_checks(false);
    let thickness = matches!(session.analysis, Some(solidcraft_engine::SurfaceAnalysis::Thickness { .. }));
    (!session.model.checking_features() && !thickness).then_some((q, scope))
}

/// A copy of `session` to draw a picture of the view from ([`solidcraft_engine::Session::drawn_copy`]).
fn drawn_copy(session: &solidcraft_engine::Session) -> solidcraft_engine::Session {
    session.drawn_copy()
}

/// The smallest and largest side, in pixels, of a `ui.render` picture; a request outside them is drawn at the nearest.
const RENDER_MIN_SIDE: f64 = 16.0;
const RENDER_MAX_SIDE: f64 = 8192.0;

fn render_model(session: &solidcraft_engine::Session, cam: &Camera, mut scene: solidcraft_viewport::Scene, q: params::Render) -> Outcome {
    use solidcraft_engine::capture;
    let w = q.width.clamp(RENDER_MIN_SIDE, RENDER_MAX_SIDE) as u32;
    let h = q.height.clamp(RENDER_MIN_SIDE, RENDER_MAX_SIDE) as u32;
    if q.transparent == Some(true) && q.labels.is_some() {
        return err("ui.render: `transparent` and `labels` cannot be used together".to_string());
    }
    if let Some(path) = q.path.as_deref().filter(|p| solidcraft_engine::io::holds_solidcraft_file(p)) {
        return err(format!(
            "ui.render: `path`: {path} is a SolidCraft design or drawing file, or cannot be read to tell, and the picture would replace it; give a .png name"
        ));
    }
    match q.supersample {
        None | Some(1 | 2) => scene.supersample = q.supersample,
        Some(f) => return err(format!("`supersample` must be 1 or 2, not {f}")),
    }
    let captured = match q.labels {
        None if q.transparent == Some(true) => capture::png_transparent(&mut scene, cam, w, h).map(|png| (png, None)),
        Some(params::RenderLabels::Bodies) => {
            capture::png_with_body_labels(session, &mut scene, cam, w, h, false).map(|(png, labels)| (png, Some(labels)))
        }
        None => capture::png(&scene, cam, w, h).map(|png| (png, None)),
    };
    let (png, labels) = match captured {
        Ok(captured) => captured,
        Err(e) => return err(format!("render failed: {e}")),
    };
    // What drew it (gpu, gpu-software or cpu), and the warning a CPU render carries.
    let mut notes: Vec<String> = capture::warning(png.renderer).map(str::to_owned).into_iter().collect();
    for (name, asked, drawn) in [("width", q.width, w), ("height", q.height, h)] {
        if asked != asked.clamp(RENDER_MIN_SIDE, RENDER_MAX_SIDE) {
            notes.push(format!("`{name}` {asked} is outside {RENDER_MIN_SIDE}..{RENDER_MAX_SIDE}, so the picture is {drawn} pixels {name}"));
        }
    }
    let warning = if notes.is_empty() { Value::Null } else { json!(notes.join("; ")) };
    let mut reply = json!({"bytes": png.bytes.len(), "renderer": png.renderer, "width": w, "height": h, "warning": warning});
    if let Some(path) = q.path {
        // Through vfs like a screenshot: the web app stores it or hands it out (#34697).
        if let Err(e) = vfs::write(&path, &png.bytes) {
            return err(e);
        }
        reply["path"] = json!(path);
    }
    if let Some(labels) = labels {
        labels.write_to(&mut reply);
    }
    ok(reply)
}

/// `app.quit {force?}`: quit, asking about unsaved designs unless forced.
fn app_quit(app: &mut SolveApp, ctx: &egui::Context, q: params::Quit) -> Outcome {
    if !q.ask
        && let Err(e) = crate::documents::check_quit_without_prompt(app, q.force)
    {
        return err(e);
    }
    // `force`: quit without asking about unsaved designs.
    if q.force {
        if !q.ask {
            // An explicit noninteractive discard also drops the recovery copies at shutdown.
            app.take_release();
            app.session.discard_unsaved();
            for slot in app.docs.background_mut() {
                slot.jobs.take_release();
                slot.session.discard_unsaved();
            }
        }
        app.docs.quit_chosen = true;
        app.quit_requested = true;
    } else {
        crate::documents::request_quit(app);
    }
    // A quit without prompts doesn't ask about the programs still at work from this installation
    // either, even one already asking: they are left running (update::at_quit). Only a quit
    // that is going ahead says so; a refused one leaves the next quit's question as it was.
    if app.quit_requested {
        app.updater.at_quit.unattended = !q.ask;
    }
    if app.ready_to_quit() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    ok(json!({"quitting": app.quit_requested, "asking": app.docs.closing.is_some() || app.docs.closing_busy.is_some()}))
}

/// `ui.camera`: the viewport's orbit camera (`target`, `yaw`, `pitch`, `roll` in radians,
/// `distance` in mm, `fov`, `up`, and `frame`: the design frame the angles are in, null for none),
/// or a new one. A field left out keeps its value, so a reply passed back sets the same view
/// again, even after the design's frame changed; angles given without `frame` are in the active
/// frame. `fov` is the angle the window draws with (see [`drawn`]). `fit`: frame the listed occurrences (ids or names;
/// `root`: the bodies outside every component), or everything (`true`), keeping the direction;
/// `false` frames nothing.
/// Nothing changes when a field is refused.
fn camera(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    let o = camera_fields(p)?;
    let sets = o.keys().any(|k| k != "fit");
    let cam = if sets { camera_set(app.cam, drawn(app), &o, p)? } else { drawn(app) };
    let fit = match o.get("fit") {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) if !crate::render_workspace::active(app) && crate::viewport::view_bounds(app).is_empty() => {
            return Err("nothing is shown to fit".into());
        }
        Some(Value::Bool(true)) => Some(None),
        Some(Value::Array(list)) if !list.is_empty() && list.len() <= 10_000 => {
            let occs = list.iter().map(|v| occurrence(&app.session, v)).collect::<Result<Vec<u64>, String>>()?;
            let b = crate::dialogs_assembly::occurrence_bounds(&app.session, &occs);
            if b.is_empty() {
                return Err("those occurrences show nothing to fit".into());
            }
            Some(Some(b))
        }
        Some(_) => return Err("`fit` must be true, false or a list of occurrences".into()),
    };
    // A read leaves a view change that is animating alone.
    if !sets && fit.is_none() {
        return serde_json::to_value(drawn(app).captured()).map_err(|e| e.to_string());
    }
    app.cancel_view_animation();
    app.viewport.orbit_free = None;
    app.cam = cam;
    match fit {
        Some(None) => app.fit_view(),
        Some(Some(b)) => app.fit_bounds(b),
        None => {}
    }
    serde_json::to_value(drawn(app).captured()).map_err(|e| e.to_string())
}

/// A `ui.camera` request's fields, each one it knows (an empty set for no params).
fn camera_fields(p: &Value) -> Result<serde_json::Map<String, Value>, String> {
    // `frame` is what a reply carries for a design with its own orientation (#6455).
    const FIELDS: [&str; 9] = ["target", "yaw", "pitch", "roll", "distance", "fov", "up", "frame", "fit"];
    let o = match p {
        Value::Null => serde_json::Map::new(),
        Value::Object(o) => o.clone(),
        _ => return Err("params must be an object".into()),
    };
    if let Some(k) = o.keys().find(|k| !FIELDS.contains(&k.as_str())) {
        return Err(format!("unknown camera field `{k}` (it takes {})", FIELDS.join(", ")));
    }
    Ok(o)
}

/// The camera that the fields `o` of a `ui.camera` request `p` set (all but `fit`), over `shown`,
/// the camera as the window draws it; `own` is the tab's own camera, whose frame, angle and up
/// axis it keeps. Nothing changes when a field is refused.
fn camera_set(own: Camera, shown: Camera, o: &serde_json::Map<String, Value>, p: &Value) -> Result<Camera, String> {
    // A `frame` key says the frame the angles are in (null: none); a bad one is refused, as the
    // view commands refuse it (#6455).
    let stated = solidcraft_viewport::stated_frame(p)?;
    let mut v = serde_json::to_value(shown).map_err(|e| e.to_string())?;
    for (k, x) in o.iter().filter(|(k, _)| *k != "fit") {
        v[k] = x.clone();
    }
    let mut cam: Camera = serde_json::from_value(v).map_err(|e| format!("bad camera: {e}"))?;
    // A reply (which always says its frame, null included) from another frame turns into the
    // active frame, keeping the view it was captured at; a partial update with no `frame` is
    // read in the active frame. A partial update that does set `frame` reads the fields it
    // leaves out (the current angles) as if they were in that frame too.
    let given = stated.unwrap_or(own.frame);
    if given == own.frame {
        cam.frame = own.frame;
    } else {
        cam = Camera { frame: given, ..cam }.in_frame(own.frame);
    }
    // The distance cap is far past any Fit (so every reply replays) and still finite in f32.
    if !cam.is_valid() || cam.distance > 1e15 || cam.pitch.abs() > std::f64::consts::FRAC_PI_2 {
        return Err("the camera must be finite, with a distance up to 1e15 mm and a pitch within ±π/2".into());
    }
    // Straight up or down keeps a heading, as the standard views do.
    let lim = std::f64::consts::FRAC_PI_2 - 1e-6;
    cam.pitch = cam.pitch.clamp(-lim, lim);
    // Perspective, its angle and the up axis are settings the camera follows, not its own.
    if cam.fov != shown.fov {
        return Err("`fov` follows Perspective view (ui.set {perspective}) and its angle (ui.prefs {perspective_fov})".into());
    }
    cam.fov = own.fov;
    if cam.up != own.up {
        return Err("`up` follows the up axis preference (ui.prefs {up_axis})".into());
    }
    Ok(cam)
}

/// `ui.camera` on a design in a background tab: the same reads and sets as [`camera`], on that
/// tab's own camera, so an agent working there can put back a view it turned (#40017). `fit`
/// frames the whole model (`true`); framing chosen occurrences needs the tab shown.
fn camera_background(session: &solidcraft_engine::Session, cam: &mut Camera, bg: &BackgroundContext<'_>, p: &Value) -> Result<Value, String> {
    let o = camera_fields(p)?;
    let shown = |c: &Camera| Camera { fov: bg.view_fov, ..*c };
    let fit = match o.get("fit") {
        None | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) if !solidcraft_engine::view::bounds(session).is_ok_and(|b| !b.is_empty()) => {
            return Err("nothing is shown to fit".into());
        }
        Some(Value::Bool(true)) => true,
        Some(Value::Array(_)) => {
            return Err(format!("{} `ui.camera` `fit` with occurrences requires the design tab to be active", solidcraft_control::NOT_RUN));
        }
        Some(_) => return Err("`fit` must be true, false or a list of occurrences".into()),
    };
    if o.keys().any(|k| k != "fit") {
        *cam = camera_set(*cam, shown(cam), &o, p)?;
    }
    if fit {
        fit_background_camera(session, cam, bg.view_fov);
    }
    serde_json::to_value(shown(cam).captured()).map_err(|e| e.to_string())
}

/// The camera as the window draws it: with the view's angle ([`SolveApp::view_fov`]), or in Render
/// with the Render camera's own.
pub(crate) fn drawn(app: &SolveApp) -> Camera {
    let mut cam = app.cam;
    if !crate::render_workspace::active(app) {
        cam.fov = app.view_fov();
    }
    cam
}

/// An occurrence by id or name (or a component's name: its first occurrence); 0 is the root.
fn occurrence(s: &solidcraft_engine::Session, v: &Value) -> Result<u64, String> {
    let key = match v {
        Value::Number(n) => n.to_string(),
        Value::String(x) => x.clone(),
        _ => return Err("an occurrence must be an id or a name".into()),
    };
    if key == "0" || key.eq_ignore_ascii_case("root") {
        return Ok(0);
    }
    s.doc
        .occurrences
        .iter()
        .find(|o| o.id.to_string() == key || o.name == key)
        .map(|o| o.id)
        .or_else(|| s.doc.find_component(&key).and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id))
        .ok_or_else(|| format!("no occurrence `{key}`"))
}

/// Save a screenshot PNG; without a `path`, in the temporary folder ([`vfs::temp_dir`], which in
/// the browser keeps it in memory: std's would panic there).
pub fn save_screenshot(image: &egui::ColorImage, path: Option<&str>) -> Value {
    let [w, h] = image.resolution();
    let path = path.map(str::to_string).unwrap_or_else(|| vfs::temp_dir().join("solidcraft-shot.png").to_string_lossy().to_string());
    match write_screenshot(image, &path) {
        Ok(()) => json!({"ok": true, "result": {"path": path, "width": w, "height": h}}),
        Err(e) => json!({"ok": false, "error": e}),
    }
}

/// [`save_screenshot`] for the request `token`, inside the folders it may use, kept in `scopes` until
/// its frame came.
pub(crate) fn save_requested_screenshot(
    scopes: &std::collections::HashMap<u64, vfs::PathScope>,
    token: u64,
    image: &egui::ColorImage,
    path: Option<&str>,
) -> Value {
    vfs::scoped(scopes.get(&token).cloned(), || save_screenshot(image, path))
}

/// Write `image` to `path` in the format its extension names (a PNG for `.png`), through
/// [`vfs`] like every other save: the disk natively, a download or browser storage in the web
/// app (#7192).
pub(crate) fn write_screenshot(image: &egui::ColorImage, path: &str) -> Result<(), String> {
    let bytes = solidcraft_control_egui::screenshot::encode(image, path)?;
    vfs::write(path, &bytes).map_err(|e| e.to_string())
}

/// A background tab saved its design file: posted to the control watch and recent files once the
/// background pass finishes borrowing `app.docs`.
pub(crate) struct BackgroundSavedEvent {
    pub(crate) document_id: String,
    pub(crate) path: Option<String>,
    pub(crate) previous_path: Option<String>,
    pub(crate) disk: Option<Value>,
}

/// Window-wide configuration and shared collectors passed to background-tab tool execution
/// without borrowing the foreground tab's session, camera, or UI state. All of the configuration
/// is only read, except the user's libraries, their places and the library picks
/// ([`crate::library_picks::keep`]).
pub(crate) struct BackgroundContext<'a> {
    pub(crate) preferences: &'a mut crate::prefs::Prefs,
    /// The user's libraries, which each command reads; a library write or `library.places.*` updates
    /// them.
    pub(crate) library_places: &'a mut crate::library_places::Places,
    pub(crate) policy: &'a crate::policy::Policy,
    pub(crate) keymap: &'a crate::keymap::Keymap,
    pub(crate) viewport_dark: bool,
    pub(crate) show_grid: bool,
    pub(crate) view_fov: f64,
    pub(crate) has_gpu: bool,
    pub(crate) help_gpu: Option<&'a str>,
    pub(crate) custom_titlebar: bool,
    pub(crate) persist_design_present: bool,
    pub(crate) open_documents: Vec<solidcraft_engine::schema::documents::OpenDocument>,
    /// The design the window shows (`document.list`'s `shown_document_id`).
    pub(crate) shown_document_id: String,
    /// Whether the File / Start page covers the designs (`document.list`'s `start_page`).
    pub(crate) start_page: bool,
    pub(crate) open_paths: Vec<String>,
    pub(crate) inspection_versions: &'a mut std::collections::BTreeMap<(u64, String), usize>,
    pub(crate) saved_events: Vec<BackgroundSavedEvent>,
    pub(crate) saved_recent_paths: Vec<String>,
    pub(crate) revoked_plugins: Vec<String>,
    /// A look was starred, or its star taken away: the Render library lists its favourites again
    /// once the pass ends.
    pub(crate) starred_look: bool,
    /// While an agent's batch runs on this tab: the answers of the readings it starts with,
    /// computed ahead on a copy ([`crate::control_job::ReadAnswers`]), which those steps take
    /// rather than computing them on the window thread.
    pub(crate) read_answers: Option<std::sync::Arc<crate::control_job::ReadAnswers>>,
}

/// Publish save notifications and recent-file entries collected from background tabs.
pub(crate) fn post_background_saved(app: &mut SolveApp, events: Vec<BackgroundSavedEvent>, recent_paths: Vec<String>) {
    let watch = app.design_watch;
    if watch.subscribed() && !events.is_empty() {
        post_open_close(app, watch);
        for event in events {
            let previous_path = event.previous_path.filter(|old| match event.path.as_deref() {
                Some(new) => !crate::documents::same_path(old, new),
                None => true,
            });
            watch.post(
                "design.saved",
                json!({"document_id": event.document_id, "path": event.path, "previous_path": previous_path, "disk": event.disk}),
            );
        }
    }
    for path in recent_paths {
        app.home.add_recent(&path);
        if let Some(session) = app.docs.background().find(|s| s.path.as_deref().is_some_and(|p| crate::documents::same_path(p, &path))) {
            crate::home::remember_session(&mut app.home, session);
        }
    }
}

/// Frame `cam` on `session`'s bounds for a background design tab (no viewport layout needed).
pub(crate) fn fit_background_camera(session: &solidcraft_engine::Session, cam: &mut Camera, fov: f64) {
    let bounds = solidcraft_engine::view::bounds(session).unwrap_or(solidcraft_engine::geom::Aabb3::EMPTY);
    if bounds.is_empty() {
        cam.target = cad_values::Vec3::ZERO;
        cam.distance = 150.0;
        return;
    }
    let previous = *cam;
    cam.fov = fov;
    cam.fit(&solidcraft_engine::render::view_bounds(&bounds));
    cam.fov = previous.fov;
    if !cam.is_valid() {
        *cam = previous;
    }
}

/// Execute an admitted agent chat control request directly against a background `DocSlot`,
/// never switching tabs or touching the foreground tab's session, camera, viewport, or undo stack.
pub(crate) fn handle_background_slot(
    slot: &mut crate::documents::DocSlot,
    bg: &mut BackgroundContext<'_>,
    shared_chat: Option<&mut crate::agent_chat::AgentChat>,
    req: &ControlRequest,
) -> Value {
    if chat_turn_cancelled(req.chat_turn.as_deref()) {
        return cancelled_chat_response();
    }
    #[cfg(feature = "usage-stats")]
    let _source = solidcraft_engine::usage::from(solidcraft_engine::usage::Source::Agent);

    // A change or a save takes the design with the part where a release still computing puts it;
    // one its scope refuses leaves the release computing.
    if !crate::control_job::is_read_only_request(req)
        && request_scope_for_control(&slot.session, req).is_ok_and(|scope| !crate::control_job::is_refused_export(req, scope.as_ref()))
        && let Err(e) = crate::joint_drag::land_behind(slot)
    {
        log::warn!("a dragged part went back: {e}");
    }
    let crate::documents::DocSlot { session, agent_chat, cam, big_operation, sketch_last_views, .. } = slot;
    let background = session.background_checks();
    session.set_background_checks(false);
    session.settle_feature_checks(true);
    // Links an app-only model brings into a background tab are read again later within its folders.
    let brought_in =
        req.app_only.then(|| request_scope_for_control(session, req).ok().flatten().map(|scope| (session.doc.links.clone(), scope))).flatten();
    let reply = if req.chat_turn.is_some() {
        let chat = shared_chat.unwrap_or(agent_chat);
        let reply = match crate::agent_chat::refuses_going_back(chat, session, req) {
            Some(why) => outcome_value(err(why)),
            None => crate::agent_chat::with_tool_request_on(chat, session, req.chat_turn.as_ref(), |session| {
                handle_background_request(session, cam, big_operation, sketch_last_views, bg, req)
            }),
        };
        crate::agent_chat::checkpoint_taken(chat, session, req, &reply);
        chat.clear_model_changes();
        reply
    } else {
        handle_background_request(session, cam, big_operation, sketch_last_views, bg, req)
    };
    if let Some((before, scope)) = brought_in {
        crate::linked_source::remember_links_brought_in(&before, &session.doc.links, &scope);
    }
    session.set_background_checks(background);
    reply
}

fn handle_background_request(
    session: &mut solidcraft_engine::Session,
    cam: &mut Camera,
    big_operation: &mut bool,
    sketch_last_views: &mut crate::SketchLastViews,
    bg: &mut BackgroundContext<'_>,
    req: &ControlRequest,
) -> Value {
    let level = match request_param_check(&req.method, &req.params) {
        Ok(level) => level,
        Err(e) => return outcome_value(err(e)),
    };
    let scope = match request_scope_for_control(session, req) {
        Ok(scope) => scope,
        Err(e) => return outcome_value(err(e)),
    };
    let p_owned;
    let strip_document = !req.method.starts_with("assistant.") && req.params.get("document").is_some();
    let p = if scope.is_none() && level.is_none() && !strip_document {
        &req.params
    } else {
        let mut p = req.params.clone();
        if let Some(o) = p.as_object_mut() {
            o.remove("allow_paths");
            o.remove("design_folders");
            o.remove("allow_open_design");
            o.remove("param_check");
            if strip_document {
                o.remove("document");
            }
        }
        p_owned = p;
        &p_owned
    };
    let mut run = |session: &mut solidcraft_engine::Session| {
        let before = matches!(req.method.as_str(), "engine.execute" | "command").then(|| session.design_revision());
        let own = session.param_check;
        if let Some(level) = level {
            session.param_check = level;
        }
        let mut reply = outcome_value(dispatch_background(session, cam, big_operation, sketch_last_views, bg, &req.method, p));
        session.param_check = own;
        if let Some(level) = level
            && let Value::Object(o) = &mut reply
        {
            o.insert("param_check".into(), json!(level.name()));
        }
        if let Some(before) = before {
            say_revisions(&mut reply, before, session.design_revision());
        }
        reply
    };
    match scope {
        Some(scope) => vfs::scoped(Some(scope), || run(session)),
        None => run(session),
    }
}

fn outcome_value(outcome: Outcome) -> Value {
    match outcome {
        Outcome::Done(v) => v,
        Outcome::Screenshot { .. } => background_screenshot_refusal(),
        Outcome::Deferred => json!({"ok": false, "error": "deferred requests require the window thread"}),
    }
}

fn dispatch_background(
    session: &mut solidcraft_engine::Session,
    cam: &mut Camera,
    big_operation: &mut bool,
    sketch_last_views: &mut crate::SketchLastViews,
    bg: &mut BackgroundContext<'_>,
    method: &str,
    p: &Value,
) -> Outcome {
    match method {
        "mcp.options" => ok(json!({"compact": bg.preferences.mcp_compact})),
        "ui.help" => with(p, |q: params::Help| {
            if q.item.is_some() {
                return err(format!("{} `ui.help` with an item requires the design tab to be active", solidcraft_control::NOT_RUN));
            }
            let diagnostics = crate::help::diagnostics_for_session(bg.has_gpu, bg.help_gpu, bg.custom_titlebar, bg.policy, session);
            ok(
                json!({"diagnostics": diagnostics, "version": crate::help::VERSION, "commit": crate::help::commit(), "built": crate::help::build_date()}),
            )
        }),
        "document.inspect" => wrap(session.execute("document.inspect", p).map_err(|e| e.to_string())),
        "document.revision" => wrap(session.execute("document.revision", p).map_err(|e| e.to_string())),
        "document.export" => wrap(crate::documents::export(session)),
        "document.saved" => wrap(crate::documents::saved(session, p)),
        "document.selection" => ok(json!({"selection": solidcraft_engine::selection_context::selection_reply(session)})),
        "engine.commands" => wrap(execute_background(session, cam, big_operation, sketch_last_views, bg, "engine.commands", json!({}))),
        "ui.render" => with(p, |q: params::Render| ui_render_background(session, cam, bg, q)),
        "ui.view" => with(p, |q: params::View| ui_view_background(session, cam, bg, q)),
        "ui.camera" => wrap(camera_background(session, cam, bg, p)),
        "engine.execute" | "command" => with(p, |q: params::Execute| {
            let id = q.command.clone();
            let held = q.dry_run.then(|| crate::library_picks::Held::of(bg.preferences));
            let result = execute_background(session, cam, big_operation, sketch_last_views, bg, &id, q.params());
            if let Some(held) = held {
                held.put_back(bg.preferences);
                crate::library_places::sync_rows(session, bg.preferences, bg.library_places);
            }
            wrap(result)
        }),
        "engine.batch" => with(p, |q: params::Batch| batch_background(session, cam, big_operation, sketch_last_views, bg, q)),
        "engine.script" => script_background(session, cam, big_operation, sketch_last_views, bg, p),
        "ui.screenshot" => Outcome::Done(background_screenshot_refusal()),
        other => err(format!("{} `{other}` requires the design tab to be active", solidcraft_control::NOT_RUN)),
    }
}

fn ui_render_background(session: &solidcraft_engine::Session, cam: &Camera, bg: &BackgroundContext<'_>, q: params::Render) -> Outcome {
    model_render_for(session, cam, bg, q).draw(session)
}

fn ui_view_background(session: &solidcraft_engine::Session, cam: &mut Camera, bg: &BackgroundContext<'_>, q: params::View) -> Outcome {
    let v = q.view.as_str();
    if v != "fit" && v != "home" && StandardView::parse(v).is_none() {
        return err(format!("unknown view `{v}`"));
    }
    match v {
        "fit" => fit_background_camera(session, cam, bg.view_fov),
        "home" => match solidcraft_engine::view::home_view(session) {
            Some(home) => *cam = home,
            None => {
                cam.set_view(StandardView::Iso);
                fit_background_camera(session, cam, bg.view_fov);
            }
        },
        v => {
            if let Some(sv) = StandardView::parse(v) {
                cam.set_view(sv);
            }
        }
    }
    ok(json!(*cam))
}

/// Commands that require the design tab to be active (window chrome, tab switches, file loaders,
/// viewport picking, live playback, or foreground GPU render workspace preparation).
pub(crate) fn background_only_refusal(id: &str) -> Option<String> {
    let foreground_only = solidcraft_engine::panels::commands::is_command(id)
        || LOADS_A_FILE.contains(&id)
        || SWITCHES_DESIGN.contains(&id)
        || id.starts_with("tab.")
        || id.starts_with("window.")
        || id.starts_with("settings.")
        || matches!(
            id,
            "file.new"
                | "file.import"
                | "file.insert_gerber"
                | "file.revert_saved"
                | "file.save_all"
                | "file.send_to_slicer"
                | "doc.recover"
                | "view.pick"
                | "timeline.play"
                | "ui.appBarReset"
                | "ui.appBarCustomize"
                // What a drag moves is the window's own choice, not a design's.
                | "assembly.drag_scope"
                | "render.start"
                | "render.export"
                | "render.preflight"
                | "render.lights.solo"
                | "render.lights.mute"
                | "render.lights.set"
                | "render.lights.add"
                | "render.lights.duplicate"
                | "render.lights.remove"
                | "plugin.install"
                | "plugin.remove"
        );
    foreground_only
        .then(|| format!("{} `{id}` requires the design tab to be active; switch to it first with document.activate", solidcraft_control::NOT_RUN))
}

fn execute_background(
    session: &mut solidcraft_engine::Session,
    cam: &mut Camera,
    big_operation: &mut bool,
    sketch_last_views: &mut crate::SketchLastViews,
    bg: &mut BackgroundContext<'_>,
    id: &str,
    params: Value,
) -> Result<Value, String> {
    let mut params = params;
    let id = solidcraft_engine::find_command(id).map_or(id, |spec| spec.id);
    if let Some(why) = background_only_refusal(id) {
        return Err(why);
    }
    if id == "document.list" {
        let _: solidcraft_engine::schema::documents::DocumentListParams =
            serde_json::from_value(if params.is_null() { json!({}) } else { params }).map_err(|e| format!("{id}: {e}"))?;
        // The caller's commands act on this background design, not on the shown one.
        let active = &session.document_id;
        let documents: Vec<_> = bg
            .open_documents
            .iter()
            .map(|doc| solidcraft_engine::schema::documents::OpenDocument {
                document_id: doc.document_id.clone(),
                name: doc.name.clone(),
                path: doc.path.clone().filter(|p| vfs::check(p).is_ok()),
                active: doc.document_id == *active,
                dirty: doc.dirty,
            })
            .collect();
        return serde_json::to_value(solidcraft_engine::schema::documents::DocumentListResult {
            active_document_id: active.clone(),
            shown_document_id: Some(bg.shown_document_id.clone()).filter(|shown| shown != active),
            documents,
            start_page: bg.start_page,
            param_warnings: Vec::new(),
        })
        .map_err(|e| format!("{id}: {e}"));
    }
    if id == "engine.commands" {
        let mut commands = session.execute(id, &params).map_err(|e| e.to_string())?;
        if let Some(rows) = commands.as_array_mut() {
            for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                let key = row.get("id").and_then(Value::as_str).and_then(|cid| crate::keymap::effective_with(bg.keymap, bg.preferences, cid));
                row.insert("shortcut".into(), json!(key));
            }
        }
        return Ok(commands);
    }
    if id.eq_ignore_ascii_case("plugin.run") || solidcraft_engine::plugin::resolve_call(session, id, &params).map_err(|e| e.to_string())?.is_some() {
        let key = if cfg!(target_arch = "wasm32") { "ui.plugins_desktop" } else { "ui.plugin_standalone" };
        return Err(solidcraft_ui_text::Locale::for_language(&bg.preferences.language).text(key).into());
    }
    if matches!(id, "file.save" | "file.save_as") && bg.persist_design_present {
        return Err(format!(
            "{} `{id}` requires the design tab to be active; switch to it first with document.activate",
            solidcraft_control::NOT_RUN
        ));
    }
    if matches!(id, "file.move" | "file.trash")
        && params.get("path").and_then(Value::as_str).is_some_and(|path| bg.open_paths.iter().any(|open| crate::documents::same_path(open, path)))
    {
        return Err("Close designs using this file before renaming, moving, or trashing it".into());
    }
    if id == "file.save_mesh" {
        solidcraft_engine::slicers::set_chosen_programs(&bg.preferences.custom_slicers);
    }
    if id == "drawing.create" {
        params = crate::prefs::new_drawing_params_for(&session.doc, bg.preferences, params);
    }
    crate::plugins::apply_policy(session, bg.preferences);
    session.set_validation(bg.preferences.validation);
    session.view_up_axis = cam.up;
    // However the tab's camera came to where it is, `view.camera` reads it from here.
    session.plugin_state.view_camera = Some(Camera { fov: bg.view_fov, ..*cam });
    crate::print_face_ui::sync(session, bg.preferences);
    crate::dialogs_library::sync(session, bg.preferences);
    crate::library_picks::sync(session, bg.preferences);
    crate::library_places::give(session, bg.library_places);

    let fit_command = !matches!(id, "view.fit" | "view.home" | "view.navigate" | "select.mode");
    let history_may_fit = session.undo.len() <= 2 || matches!(id, "edit.undo" | "edit.restore_checkpoint" | "sketch.finish");
    // A reading adds no body, so it never fits the view. A design just opened behind another tab
    // has a short history and was never placed: its first list placed every part of it here.
    let adds_bodies = !solidcraft_engine::control_pending::command_reads_only(id);
    let was_empty = fit_command && adds_bodies && history_may_fit && session.world_state().is_ok_and(|world| world.bodies.is_empty());

    let saved_from = if matches!(id, "file.save" | "file.save_as") { session.path.clone() } else { None };
    let t0 = crate::now_ms();
    // A reading of an agent's batch already answered on a copy takes that answer.
    let result = match bg.read_answers.as_ref().and_then(|answers| answers.take(session, id, &params)) {
        Some(reply) => Ok(reply),
        None => session.execute(id, &params).map_err(|e| e.to_string()),
    };
    // The user's libraries, their places and the library picks, as the window's own commands keep them.
    let result = match result {
        Ok(v) if id.starts_with("library.places.") => crate::library_places::command(session, bg.preferences, bg.library_places, id, &v),
        Ok(v) if crate::library_places::writes(id) => {
            crate::library_places::adopt(session, bg.library_places);
            Ok(v)
        }
        Ok(v) if crate::library_picks::takes(id) => crate::library_picks::keep(bg.preferences, id, &v).map(|starred_look| {
            bg.starred_look |= starred_look;
            v
        }),
        result => result,
    };
    *big_operation |= crate::now_ms() - t0 >= crate::recovery_ui::BIG_OPERATION_MS;
    // A line of the log, as the shown design's commands have.
    note_background_command(session, sketch_last_views, &bg.preferences.language, id, &result);

    if let Ok(v) = &result {
        if id.eq_ignore_ascii_case("plugin.inspect")
            && let Some(pid) = v.pointer("/manifest/id").and_then(Value::as_str)
        {
            bg.inspection_versions.insert((session.uid, pid.to_owned()), crate::control_job::next_plugin_inspection());
        }
        if id.eq_ignore_ascii_case("plugin.revoke")
            && v.get("revoked").and_then(Value::as_bool) == Some(true)
            && let Some(pid) = v.get("id").and_then(Value::as_str)
        {
            bg.revoked_plugins.push(pid.to_owned());
        }
        if matches!(id, "file.save" | "file.save_as") {
            let disk = session.disk.as_ref().map(|d| json!({"len": d.len, "modified_ns": d.modified_ns.map(|n| n.to_string())}));
            bg.saved_events.push(BackgroundSavedEvent {
                document_id: session.document_id.clone(),
                path: session.path.clone(),
                previous_path: saved_from,
                disk,
            });
            if let Some(path) = session.path.clone() {
                bg.saved_recent_paths.push(path);
            }
        }
        if id == "view.fit" {
            fit_background_camera(session, cam, bg.view_fov);
        } else if id == "view.home" {
            match solidcraft_engine::view::home_view(session) {
                Some(home) => *cam = home,
                None => {
                    cam.set_view(StandardView::Iso);
                    fit_background_camera(session, cam, bg.view_fov);
                }
            }
        } else if was_empty
            && session.active_sketch.is_none()
            && session.undo.len() <= 2
            && crate::open_meshing::session_world(session).bodies.len() == 1
        {
            fit_background_camera(session, cam, bg.view_fov);
        }
        if let Some(mut to) = session.camera.take()
            && to.is_valid()
        {
            to.up = cam.up;
            *cam = to;
        }
        session.plugin_state.view_camera = Some(Camera { fov: bg.view_fov, ..*cam });
    }
    result
}

/// Record ticket log, session console echo, and saved sketch view cleanup for a background-tab
/// command result, shared between direct background execution and off-thread batch adoption.
pub(crate) fn note_background_command(
    session: &mut solidcraft_engine::Session,
    sketch_last_views: &mut crate::SketchLastViews,
    language: &str,
    id: &str,
    result: &Result<Value, String>,
) {
    crate::issue_report::ticket::log_command(id, result, " on a background tab");
    let language = solidcraft_ui_text::Locale::for_language(language);
    match result {
        Ok(v) => {
            if v.get("continuous").and_then(Value::as_bool) != Some(true) {
                let label = crate::agent_label::name_in(language, id);
                session.echo(tr!(language, "ui.command_done", command = label.as_str()));
            }
            if id == "sketch.create"
                && let Some(sketch) = v.get("sketch").and_then(Value::as_u64)
            {
                sketch_last_views.forget(sketch);
            }
            if matches!(id, "edit.undo" | "edit.redo" | "timeline.delete") {
                let doc = &session.doc;
                sketch_last_views.retain_existing(|sketch| doc.feature(sketch).is_some());
            }
        }
        Err(e) => session.echo(crate::friendly_error(id, e)),
    }
}

fn batch_background(
    session: &mut solidcraft_engine::Session,
    cam: &mut Camera,
    big_operation: &mut bool,
    sketch_last_views: &mut crate::SketchLastViews,
    bg: &mut BackgroundContext<'_>,
    q: params::Batch,
) -> Outcome {
    let steps = &q.commands;
    if steps.len() > MAX_BATCH {
        return err(format!("engine.batch: commands must be an array of at most {MAX_BATCH} steps"));
    }
    if bg.persist_design_present && steps.iter().any(|step| save_command(step).is_some()) {
        return err("send file.save or file.save_as as a standalone command to wait for browser storage");
    }
    if let Some(why) = batch_refusal(steps) {
        return err(why);
    }
    for step in steps {
        if let Some(raw) = command(step) {
            let cid = solidcraft_engine::find_command(raw).map_or(raw, |spec| spec.id);
            if let Some(why) = background_only_refusal(cid) {
                return err(why);
            }
        }
    }
    let answers = bg.read_answers.clone();
    let held = (q.discard || q.dry_run).then(|| crate::library_picks::Held::of(bg.preferences));
    let reply = batch_on(session, &q, answers.as_deref(), |session, id, params| {
        execute_background(session, cam, big_operation, sketch_last_views, bg, id, params)
    });
    if let Some(held) = held {
        held.put_back(bg.preferences);
        crate::library_places::sync_rows(session, bg.preferences, bg.library_places);
    }
    ok(reply)
}

/// The steps of a batch run on `session`, each by `run`, as the window runs them: a background
/// tab's batch, and a dry run's batch on a copy of the window's design. `answers`: those of the
/// readings computed ahead, whose times the timing rows give. The batch's result.
pub(crate) fn batch_on(
    session: &mut solidcraft_engine::Session,
    q: &params::Batch,
    answers: Option<&crate::control_job::ReadAnswers>,
    mut run: impl FnMut(&mut solidcraft_engine::Session, &str, Value) -> Result<Value, String>,
) -> Value {
    let steps = &q.commands;
    let rollback = q.rollback;
    if let Some(refusal) = solidcraft_engine::batch_preflight::check(steps, session.param_check, &["view.pick"]) {
        return refusal.reply(steps.len(), rollback);
    }
    let profile = q.profile;
    let timed = profile || q.timings;
    let mut rows = Vec::new();
    let clock = timing::Clock::start();
    let mut ahead_ms = 0.0;
    // Held, as the window's (`batch_steps`).
    let own = json!({"internal": true, "held": true});
    let checkpoint = if rollback { session.execute("edit.checkpoint", &own).ok().and_then(|v| v["checkpoint"].as_u64()) } else { None };
    if let Some(id) = checkpoint.filter(|_| q.discard || q.dry_run) {
        session.dry_checkpoint(id);
    }
    let failing_before = solidcraft_engine::batch_failing::Before::read(session);
    let mut results = Vec::with_capacity(steps.len());
    let coalesce = q.coalesce_parameters;
    let coalesce_edits = q.coalesce_edits;
    let plan = batch_params::plan(steps, coalesce);
    let mut plan_idx = 0;
    let mut defer_edits = coalesce_edits;
    let mut after_deferred = false;
    let mut active_run: Option<ActiveEditRun> = None;
    while let Some(run_of) = plan.get(plan_idx) {
        let mut replay_run = false;
        let singles = match run_of {
            batch_params::BatchRun::Step(i) => vec![*i],
            batch_params::BatchRun::Params { steps: indices, changes } => {
                let last_i = indices.last().copied().unwrap_or(0);
                let mut deferring = defer_edits && coalesce_edits && defers_to_next_edit(steps, last_i, true);
                if !after_deferred && deferring {
                    if let Some(rc) = session.execute("edit.checkpoint", &json!({"internal": true})).ok().and_then(|v| v["checkpoint"].as_u64()) {
                        active_run = Some(ActiveEditRun { plan_idx, checkpoint: rc, results_len: results.len(), rows_len: rows.len() });
                    } else {
                        deferring = false;
                    }
                }
                let in_run = deferring || after_deferred;
                after_deferred = deferring;
                session.set_defer_edit_refreshes(deferring);
                let (r, took) = timing::time(profile, || run(session, "parameters.change", batch_params::combined_params(changes)));
                session.set_defer_edit_refreshes(false);
                match r {
                    Ok(v) => {
                        if timed {
                            rows.push(took.to_json(indices.first().copied().unwrap_or(0), "parameters.change"));
                        }
                        results.extend(batch_params::step_results(steps, indices, &v));
                        if in_run
                            && !deferring
                            && let Some(ar) = active_run.take()
                        {
                            let _ = session.execute("edit.restore_checkpoint", &json!({"checkpoint": ar.checkpoint, "forget": true}));
                        }
                        plan_idx += 1;
                        continue;
                    }
                    Err(_) => {
                        if in_run
                            && let Some(ar) = active_run.take()
                            && session.execute("edit.restore_checkpoint", &json!({"checkpoint": ar.checkpoint})).is_ok()
                        {
                            results.truncate(ar.results_len);
                            rows.truncate(ar.rows_len);
                            after_deferred = false;
                            defer_edits = false;
                            plan_idx = ar.plan_idx;
                            continue;
                        }
                        after_deferred = false;
                        indices.clone()
                    }
                }
            }
        };
        for i in singles {
            let Some(step) = steps.get(i) else { continue };
            let mut deferring = defer_edits && coalesce_edits && defers_to_next_edit(steps, i, true);
            if !after_deferred && deferring {
                if let Some(rc) = session.execute("edit.checkpoint", &json!({"internal": true})).ok().and_then(|v| v["checkpoint"].as_u64()) {
                    active_run = Some(ActiveEditRun { plan_idx, checkpoint: rc, results_len: results.len(), rows_len: rows.len() });
                } else {
                    deferring = false;
                }
            }
            let in_run = deferring || after_deferred;
            after_deferred = deferring;
            session.set_defer_edit_refreshes(deferring);
            let (r, took) = timing::time(profile, || match command(step) {
                Some(id) => step_params(step).and_then(|p| run(session, id, p)),
                None => Err("missing `command`".to_string()),
            });
            session.set_defer_edit_refreshes(false);
            let ahead = answers.and_then(crate::control_job::ReadAnswers::took_ahead);
            ahead_ms += ahead.map_or(0.0, |ahead| ahead.ms);
            if timed {
                rows.push(crate::control_job::step_timing(took, ahead, profile, i, command(step).unwrap_or_default()));
            }
            match r {
                Ok(v) => {
                    results.push(v);
                    if in_run
                        && !deferring
                        && let Some(ar) = active_run.take()
                    {
                        let _ = session.execute("edit.restore_checkpoint", &json!({"checkpoint": ar.checkpoint, "forget": true}));
                    }
                }
                Err(e) => {
                    if in_run
                        && let Some(ar) = active_run.take()
                        && session.execute("edit.restore_checkpoint", &json!({"checkpoint": ar.checkpoint})).is_ok()
                    {
                        results.truncate(ar.results_len);
                        rows.truncate(ar.rows_len);
                        after_deferred = false;
                        defer_edits = false;
                        plan_idx = ar.plan_idx;
                        replay_run = true;
                        break;
                    }
                    if let Some(ar) = active_run.take() {
                        let _ = session.execute("edit.restore_checkpoint", &json!({"checkpoint": ar.checkpoint, "forget": true}));
                    }
                    let restored = checkpoint.is_some_and(|id| session.execute("edit.restore_checkpoint", &json!({"checkpoint": id})).is_ok());
                    let failed = json!({"index": i, "command": command(step), "error": e});
                    let reply = json!({"completed": i, "results": results, "failed": failed, "undone": if restored { i } else { 0 }, "rolled_back": restored});
                    return with_timings(reply, timed, rows, clock.ms() + ahead_ms);
                }
            }
        }
        if !replay_run {
            plan_idx += 1;
        }
    }
    if let Some(ar) = active_run.take() {
        let _ = session.execute("edit.restore_checkpoint", &json!({"checkpoint": ar.checkpoint, "forget": true}));
    }
    let forgotten = checkpoint.and_then(|id| session.execute("edit.restore_checkpoint", &json!({"checkpoint": id, "forget": true})).ok());
    let reply = recovery_kept(json!({"completed": results.len(), "results": results, "undone": 0}), forgotten.as_ref());
    with_timings(failing_before.add_to(session, reply), timed, rows, clock.ms() + ahead_ms)
}

fn script_background(
    session: &mut solidcraft_engine::Session,
    cam: &mut Camera,
    big_operation: &mut bool,
    sketch_last_views: &mut crate::SketchLastViews,
    bg: &mut BackgroundContext<'_>,
    p: &Value,
) -> Outcome {
    let steps = p.as_array().or_else(|| p.get("commands").and_then(Value::as_array));
    if steps.is_some_and(|steps| steps.iter().any(|step| batch_step_command(step).is_some_and(|id| id.eq_ignore_ascii_case("plugin.run")))) {
        return err(tr!("ui.plugin_standalone"));
    }
    if steps.is_some_and(|steps| has_plugin_management_steps(steps)) {
        return err(tr!("ui.plugin_management_standalone"));
    }
    let steps = match solidcraft_engine::script_steps(p) {
        Ok(steps) => steps,
        Err(e) => return err(e),
    };
    if bg.persist_design_present && steps.iter().any(|step| save_command(step).is_some()) {
        return err("send file.save or file.save_as as a standalone command to wait for browser storage");
    }
    if let Some(c) = steps.iter().find_map(switches_design) {
        return err(format!("engine.script unavailable: {c} switches to another design (send it on its own)"));
    }
    for step in steps {
        if let Some(raw) = command(step) {
            let cid = solidcraft_engine::find_command(raw).map_or(raw, |spec| spec.id);
            if let Some(why) = background_only_refusal(cid) {
                return err(why);
            }
        }
    }
    let mut results = Vec::with_capacity(steps.len());
    for (i, step) in steps.iter().enumerate() {
        let Some(id) = command(step) else {
            return err(format!("script step {}: missing `command`", i + 1));
        };
        match script_step_params(p, step).and_then(|params| execute_background(session, cam, big_operation, sketch_last_views, bg, id, params)) {
            Ok(result) => results.push(result),
            Err(error) => return err(format!("step {} ({id}): {error}", i + 1)),
        }
    }
    ok(json!(results))
}

#[cfg(test)]
pub(crate) mod tests {
    /// Runs command `id` on `session` as the design of a background tab.
    pub(crate) fn run_behind(session: &mut solidcraft_engine::Session, id: &str, params: Value) -> Result<Value, String> {
        let mut h = crate::scenario::Harness::new();
        let mut bg = super::BackgroundContext {
            preferences: &mut h.app.preferences,
            library_places: &mut h.app.library_places,
            policy: &h.app.policy,
            keymap: &h.app.keymap,
            viewport_dark: false,
            show_grid: true,
            view_fov: 45.0,
            has_gpu: false,
            help_gpu: None,
            custom_titlebar: false,
            persist_design_present: false,
            open_documents: Vec::new(),
            shown_document_id: h.app.session.document_id.clone(),
            start_page: false,
            open_paths: Vec::new(),
            inspection_versions: &mut h.app.plugins.inspection_versions,
            saved_events: Vec::new(),
            saved_recent_paths: Vec::new(),
            revoked_plugins: Vec::new(),
            starred_look: false,
            read_answers: None,
        };
        let (mut cam, mut big, mut sketch_views) = (h.app.cam, false, crate::SketchLastViews::default());
        super::execute_background(session, &mut cam, &mut big, &mut sketch_views, &mut bg, id, params)
    }

    /// The drag scope is the window's choice: asked of a design in a background tab, it is
    /// refused rather than answered without reaching the window.
    #[test]
    fn the_drag_scope_is_set_only_on_the_shown_design() {
        let why = super::background_only_refusal("assembly.drag_scope").expect("refused in a background tab");
        assert!(why.contains("requires the design tab to be active"), "{why}");
        assert!(super::background_only_refusal("joint.reach").is_none());
    }

    /// `view.camera` answers with the camera of this moment: a script that turns the view and asks
    /// before the window has drawn again is not told where the view was.
    #[test]
    fn a_camera_query_follows_a_turn_made_since_the_last_frame() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        // `Harness::call` draws frames before it returns, and a frame notes the camera again.
        let ask = |h: &mut crate::scenario::Harness, method: &str, params: Value| {
            let (request, _reply) = ControlRequest::new(method, params);
            let Outcome::Done(answer) = handle(&mut h.app, &h.ctx, &request) else { panic!("{method} answers at once") };
            answer
        };
        for (method, params) in [
            ("engine.execute", json!({"command":"view.front","params":{}})),
            ("ui.camera", json!({"target":[1,2,3],"distance":120,"yaw":0.3,"pitch":0.7})),
        ] {
            let before = h.app.cam;
            let turned = ask(&mut h, method, params);
            assert_eq!(turned["ok"], true, "{turned}");
            assert_ne!(h.app.cam, before, "{method} turned the view");
            let query = ask(&mut h, "engine.execute", json!({"command":"view.camera","params":{}}));
            assert_eq!(query["ok"], true, "{query}");
            assert_eq!(query["result"]["camera"], json!(super::drawn(&h.app).captured()), "after {method}");
        }
    }

    #[test]
    fn background_camera_query_follows_camera_commands() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let background = solidcraft_engine_app::session();
        let document = background.document_id.clone();
        crate::documents::open_tab_behind(&mut h.app, background).unwrap();
        h.frames(2);
        let shown_camera = h.app.cam;
        let (front, _) = h.call_queued("engine.execute", json!({"document":document,"command":"view.front","params":{}}));
        assert_eq!(front["ok"], true, "{front}");
        let (query, _) = h.call_queued("engine.execute", json!({"document":document,"command":"view.camera","params":{}}));
        assert_eq!(query["ok"], true, "{query}");
        assert_eq!(query["result"]["camera"], front["result"]["camera"]);
        assert_eq!(h.app.cam, shown_camera);
        assert_eq!(h.app.docs.active, 0);
    }

    fn units_intent() -> Value {
        json!({"node":"status/units","instance":{"module":"status","instance":0},"act":"activate","phase":"commit"})
    }

    fn describe_before_paint(h: &crate::scenario::Harness, all: bool) -> Value {
        h.app.describe_modules(&h.ctx, crate::module_host::Describe { module: None, all }).unwrap()
    }

    #[test]
    fn control_selection_filter_describes_and_toggles_an_entity_kind() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frames(2);
        h.step(&json!({"click":{"handle":"nav:slot:selection_mode"}})).unwrap();
        let describe = |h: &mut crate::scenario::Harness| {
            let reply = h.call("ui.describe", json!({}));
            reply["result"]["modules"].as_array().unwrap().iter().find(|module| module["role"] == "selection_filter").unwrap().clone()
        };
        let module = describe(&mut h);
        assert_eq!(module["visible"], true);
        let edges = |module: &Value| {
            module["root"]["kind"]["group"]["children"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["id"] == "selection_filter/filter:edges")
                .unwrap()
                .clone()
        };
        let node = edges(&module);
        assert_eq!(node["kind"]["action"]["availability"], "enabled");
        assert_eq!(node["kind"]["action"]["checked"], true);
        let (reply, _) = h.call_queued("ui.intent", json!({"node":node["id"], "instance":module["instance"], "act":"activate", "phase":"commit"}));
        assert_eq!(reply["result"]["results"][0]["outcome"], "handled");
        assert!(h.app.ui.pick_off.iter().any(|key| key == "edges"));
        assert_eq!(edges(&describe(&mut h))["kind"]["action"]["checked"], false);
    }

    #[test]
    fn control_describe_status_visibility_and_translated_action() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        h.app.preferences.language = "de".into();
        h.frame();
        // Change the model between paints. Only an on-demand description can see this yet.
        std::sync::Arc::make_mut(&mut h.app.session.doc).units = "in".into();
        let visible = h.call("ui.describe", json!({"module":"status"}));
        let view = &visible["result"];
        assert_eq!(view["modules"].as_array().unwrap().len(), 1);
        let status = &view["modules"][0];
        assert_eq!(status["id"], "status");
        assert_eq!(status["role"], "status_line");
        assert_eq!(status["visible"], true);
        assert_eq!(view["caps"]["inputs"], json!(["mouse", "keyboard"]));
        let units = &status["root"]["kind"]["group"]["children"][0];
        assert_eq!(units["id"], "status/units");
        assert_eq!(units["kind"]["action"]["label"], json!({"user":"mm"}));
        assert_eq!(units["kind"]["action"]["help"]["msg"]["id"], "status.units_tip");
        {
            let _language = solidcraft_ui_text::scope("de");
            let tip = solidcraft_ui_text::tr_by_id("status.units_tip");
            assert_ne!(tip, "status.units_tip");
            assert_eq!(view["strings"]["status.units_tip"], tip);
        }
        h.app.home.open = true;
        assert_eq!(describe_before_paint(&h, false)["modules"], json!([]));
        assert_eq!(describe_before_paint(&h, true)["modules"][0]["visible"], false);
        h.app.home.open = false;
        h.app.preferences.status_bar = false;
        // Hidden by a preference before any repaint: not reported as visible.
        assert!(h.call("ui.describe", json!({"all":false}))["result"]["modules"].as_array().unwrap().iter().all(|m| m["id"] != "status"));
        h.frame();
        assert!(h.call("ui.describe", json!({"all":false}))["result"]["modules"].as_array().unwrap().iter().all(|m| m["id"] != "status"));
        let hidden = h.call("ui.describe", json!({"all":true}));
        let status = hidden["result"]["modules"].as_array().unwrap().iter().find(|module| module["id"] == "status").unwrap();
        assert_eq!(status["visible"], false);
        assert_eq!(status["root"]["kind"]["group"]["children"][0]["kind"]["action"]["label"], json!({"user":"in"}));
    }

    #[test]
    fn control_notices_activate_and_dismiss_the_described_message() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":4,"width":3,"height":2})).unwrap();
        h.app.set_status("Box created", false);
        h.app.status_undo = true;
        h.frame();
        let describe = |h: &mut crate::scenario::Harness| {
            let modules = h.call("ui.describe", json!({}))["result"]["modules"].as_array().unwrap().clone();
            assert!(modules.iter().any(|m| m["role"] == "viewport_overlay"));
            modules.into_iter().find(|m| m["role"] == "notices").unwrap()
        };
        let status = |module: &Value, text: &str| {
            module["root"]["kind"]["feed"]["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["kind"]["notice"]["text"]["user"] == text)
                .unwrap()
                .clone()
        };
        let module = describe(&mut h);
        let first = status(&module, "Box created");
        assert_eq!(first["hints"]["anchor"], json!({"viewport":"bottom_trailing"}));
        let actions = first["kind"]["notice"]["actions"].as_array().unwrap();
        let undo = actions.iter().find(|a| a["kind"]["action"]["action"]["command"]["id"] == "edit.undo").unwrap();
        let post = |h: &mut crate::scenario::Harness, target: &Value, act: &str| {
            h.call_queued(
                "ui.intent",
                json!({
                    "node":target,"instance":module["instance"],"act":act,"phase":"commit"
                }),
            )
            .0["result"]["results"][0]["outcome"]
                .clone()
        };
        let before = h.app.session.doc.features.len();
        assert_eq!(post(&mut h, &undo["id"], "activate"), "handled");
        assert!(h.app.session.doc.features.len() < before);
        h.app.set_status("Second message", true);
        let next = status(&describe(&mut h), "Second message");
        assert_ne!(first["id"], next["id"]);
        assert_eq!(post(&mut h, &first["id"], "dismiss"), "unroutable");
        assert_eq!(next["kind"]["notice"]["severity"], "error");
        let close = next["kind"]["notice"]["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["kind"]["action"]["action"]["ui"].get("dismiss").is_some())
            .unwrap();
        assert_eq!(post(&mut h, &close["id"], "activate"), "handled");
        assert!(h.app.status.is_none());
    }

    /// A 40 mm plate saved by 0.67.0 whose chamfered bore this version rebuilds differently: the
    /// open keeps the saved body and offers the rebuilt one. A 60 mm length changes nothing in the
    /// body shown, and the window says so, with the button that shows the rebuilt plate, 60 mm long.
    #[test]
    fn an_edit_a_kept_body_ignores_offers_the_rebuilt_body() {
        let mut h = crate::scenario::Harness::new();
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/plate-chamfered-bore-0.67.0.sc");
        h.app.run("doc.open", json!({"path": fixture})).unwrap();
        h.app.home.open = false;
        let long = |h: &crate::scenario::Harness| {
            let state = h.app.session.model.state();
            let b = state.body("Body1").unwrap().measure().unwrap().bbox;
            b.max.x - b.min.x
        };
        // The first frame looks at the design; nothing was edited.
        h.frame();
        assert!(!h.app.status_use_rebuilt);
        let kept = h.app.session.kept_as_saved();
        assert_eq!(kept.len(), 1, "the saved body is kept");
        let base = crate::timeline::kept_tip(&h.app.session.doc, kept[0].base).unwrap();
        assert!(base.contains("Body1 as it was saved") && base.contains("Use Rebuilt Body"), "{base}");
        assert!(crate::timeline::kept_tip(&h.app.session.doc, kept[0].remove.unwrap()).is_some());
        assert_eq!(crate::timeline::kept_items(&h.app.session, kept[0].base).len(), 1);
        let box1 = h.app.session.doc.features[0].id;
        assert!(crate::timeline::kept_tip(&h.app.session.doc, box1).is_none());

        h.app.run("parameters.change", json!({"name": "d1", "expression": "60 mm"})).unwrap();
        h.frame();
        assert!((long(&h) - 40.0).abs() < 1e-6, "the saved body stays");
        let said = h.app.status.as_ref().unwrap().0.clone();
        assert!(said.contains("Body1 did not change"), "{said}");
        assert_eq!(h.app.status_rebuilt_bodies, ["Body1"], "the button switches the body the message names");
        let modules = h.call("ui.describe", json!({}))["result"]["modules"].as_array().unwrap().clone();
        let module = modules.into_iter().find(|m| m["role"] == "notices").unwrap();
        let entries = module["root"]["kind"]["feed"]["entries"].as_array().unwrap();
        let notice = entries.iter().find(|n| n["kind"]["notice"]["text"]["user"] == said).unwrap();
        let actions = notice["kind"]["notice"]["actions"].as_array().unwrap();
        let switch = actions.iter().find(|a| a["id"].as_str().is_some_and(|id| id.ends_with("/use_rebuilt"))).unwrap();
        let undo = h.app.session.undo.len();
        h.call_queued("ui.intent", json!({"node": switch["id"], "instance": module["instance"], "act": "activate", "phase": "commit"}));
        for _ in 0..2000 {
            if h.app.session.kept_as_saved().is_empty() {
                break;
            }
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!((long(&h) - 60.0).abs() < 1e-6, "the rebuilt body, with the edit");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        h.frame();
        assert!(!h.app.status_use_rebuilt);

        // Undone, the saved body is back, and the undo is no edit to warn of.
        h.app.run("edit.undo", json!({})).unwrap();
        h.frame();
        assert!((long(&h) - 40.0).abs() < 1e-6 && !h.app.status_use_rebuilt);

        // The message is about this design: it offers nothing in another one opened over it.
        h.app.run("parameters.change", json!({"name": "d1", "expression": "50 mm"})).unwrap();
        h.frame();
        assert!(h.app.offers_rebuilt());
        h.app.run("file.new", json!({"name": "Other", "new_tab": true})).unwrap();
        assert!(!h.app.offers_rebuilt());
        h.frame();
        assert!(!h.app.offers_rebuilt());
    }

    /// #38721: a join an older design had suppressed is brought back: the window says which step to check.
    #[test]
    fn a_join_brought_back_says_the_step_to_check() {
        let mut h = crate::scenario::Harness::new();
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/spoked-wheel-9-0.69.0.sc");
        let mut doc = solidcraft_engine::io::read_design(&std::fs::read(fixture).unwrap()).unwrap();
        for f in doc.features.iter_mut().filter(|f| ["J", "Pat"].contains(&f.name.as_str())) {
            f.suppressed = true;
        }
        let path = std::env::temp_dir().join(format!("solidcraft-join-brought-back-{}.json", std::process::id()));
        std::fs::write(&path, doc.to_json()).unwrap();
        h.app.run("doc.open", json!({"path": path})).unwrap();
        std::fs::remove_file(&path).unwrap();
        // Evaluated on another thread, as the timeline's menu runs it.
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(60));
        h.app.run_heavy("timeline.suppress", json!({"features": ["J", "Pat"], "suppressed": false})).unwrap();
        let (said, _, error) = h.app.status.clone().unwrap();
        assert!(said.contains("check that Mv, made on one of them") && !error, "{said}");
    }

    /// #37253: a wheel whose hub and rim 0.69.0 saved as one body opens as one. The message says so with
    /// the button that makes them two, which the menus of the steps that keep it one have too.
    #[test]
    fn a_body_saved_as_one_offers_its_separate_bodies() {
        let mut h = crate::scenario::Harness::new();
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/spoked-wheel-19-0.69.0.sc");
        let reply = h.app.run("doc.open", json!({"path": fixture})).unwrap();
        h.app.home.open = false;
        let wheels = |h: &crate::scenario::Harness| h.app.session.model.state().bodies.iter().filter(|b| b.name.starts_with("Wheel")).count();
        assert_eq!(wheels(&h), 1);
        h.app.set_status(reply["warnings"].to_string(), false);
        crate::timeline::offer_rebuilt(&mut h.app, &reply);
        h.frame();
        assert!(h.app.offers_rebuilt(), "{reply}");
        let pattern = h.app.session.doc.features.iter().find(|f| f.name == "Pat").unwrap().id;
        let items = |h: &crate::scenario::Harness| crate::timeline::kept_items(&h.app.session, pattern).len();
        assert_eq!(items(&h), 1);
        let modules = h.call("ui.describe", json!({}))["result"]["modules"].as_array().unwrap().clone();
        let module = modules.into_iter().find(|m| m["role"] == "notices").unwrap();
        let entries = module["root"]["kind"]["feed"]["entries"].as_array().unwrap();
        let switch = entries
            .iter()
            .flat_map(|n| n["kind"]["notice"]["actions"].as_array().unwrap())
            .find(|a| a["id"].as_str().is_some_and(|id| id.ends_with("/use_rebuilt")))
            .unwrap();
        h.call_queued("ui.intent", json!({"node": switch["id"], "instance": module["instance"], "act": "activate", "phase": "commit"}));
        for _ in 0..2000 {
            if wheels(&h) == 2 {
                break;
            }
            h.frame();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((wheels(&h), items(&h)), (2, 0));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((wheels(&h), items(&h)), (1, 1));
    }

    /// The edit window of the feature that made a kept body sends the body's name back: OK leaves the
    /// one body shown, never the edited one beside it, and says that the edit does not show. A name
    /// typed there goes to the body shown.
    #[test]
    fn the_edit_window_of_a_kept_bodys_feature_leaves_one_body_and_says_so() {
        let mut h = crate::scenario::Harness::new();
        let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/src/tests/fixtures/plate-chamfered-bore-0.67.0.sc");
        h.app.run("doc.open", json!({"path": fixture})).unwrap();
        h.app.home.open = false;
        h.frame();
        for (length, typed, shown) in [("60 mm", None, "Body1"), ("70 mm", Some("Plate"), "Plate")] {
            h.step(&json!({"call": "ui.editFeature", "params": {"feature": "Box1"}})).unwrap();
            h.frames(8);
            let d = h.app.dialog.as_mut().expect("the edit window");
            assert_eq!(d.extra.get("body_name"), Some(&json!("Body1")), "the window shows the name and sends it");
            if let Some(name) = typed {
                d.extra.insert("body_name".into(), json!(name));
            }
            let crate::dialogs::Kind::Primitive { fields, .. } = &mut d.kind else { panic!("Box") };
            fields.iter_mut().find(|(key, _)| *key == "length").unwrap().1 = length.into();
            h.frames(4);
            h.step(&json!({"widget": "OK"})).unwrap();
            h.frames(8);
            assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().map(|d| &d.error));
            let state = h.app.session.model.state();
            assert_eq!(state.bodies.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(), [shown]);
            let volume = state.bodies[0].measure().unwrap().volume;
            assert!((volume - 15087.726).abs() < 1e-2, "as saved: {volume}");
            let said = h.app.status.as_ref().unwrap().0.clone();
            assert!(said.contains(&format!("{shown} did not change")) && h.app.offers_rebuilt(), "{said}");
        }
        h.app.run("timeline.use_rebuilt", json!({})).unwrap();
        let state = h.app.session.model.state();
        assert_eq!(state.bodies.len(), 1);
        // 30 mm more of the 40 x 10 section than the rebuilt 15079.545.
        let volume = state.body("Plate").unwrap().measure().unwrap().volume;
        assert!((volume - 27079.545).abs() < 1e-2, "{volume}");
    }

    #[test]
    fn control_describe_status_after_document_activation_before_paint() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("file.new", json!({"name":"A"})).unwrap();
        let first = h.app.session.document_id.clone();
        h.app.run("file.new", json!({"name":"B","new_tab":true})).unwrap();
        std::sync::Arc::make_mut(&mut h.app.session.doc).units = "in".into();
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        h.frame();
        let units = "/modules/0/root/kind/group/children/0/kind/action/label/user";
        let visible = h.call("ui.describe", json!({"module":"status"}));
        assert_eq!(visible["result"].pointer(units), Some(&json!("in")));
        h.app.run("document.activate", json!({"document_id":first})).unwrap();
        assert_eq!(describe_before_paint(&h, false)["modules"], json!([]));
        let all = describe_before_paint(&h, true);
        let Some(status) = all["modules"].as_array().and_then(|m| m.iter().find(|m| m["id"] == "status")) else { panic!("no status module: {all}") };
        let current = json!({"modules": [status]});
        assert_eq!(current.pointer(units), Some(&json!("mm")));
        assert_eq!(status["visible"], false);
    }

    #[test]
    fn control_command_search_sets_query_and_starts_the_described_result() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.ribbon_reveal = true;
        h.frame();
        let describe = |h: &mut crate::scenario::Harness| h.call("ui.describe", json!({"module":"search"}))["result"]["modules"][0].clone();
        let initial = describe(&mut h);
        assert_eq!(initial["role"], "command_search");
        let field = &initial["root"]["kind"]["group"]["children"][0];
        assert_eq!(field["kind"]["value"]["ty"], "search");
        let post = |h: &mut crate::scenario::Harness, node: &Value, act: Value| {
            let reply = h.call_queued("ui.intent", json!({"instance":initial["instance"],"node":node,"act":act,"phase":"commit"})).0;
            assert_eq!(reply["result"]["results"][0]["outcome"], "handled", "{reply}");
        };
        post(&mut h, &field["id"], json!({"set":{"search":"parameters.change"}}));
        let current = describe(&mut h);
        let children = &current["root"]["kind"]["group"]["children"];
        assert_eq!(children[0]["kind"]["value"]["value"], json!({"search":"parameters.change"}));
        let result = &children[1]["kind"]["collection"]["window"]["rows"][0]["actions"][0];
        assert_eq!(result["kind"]["action"]["action"]["command"]["id"], "parameters.change");
        post(&mut h, &result["id"], json!("activate"));
        assert!(h.app.params.is_some());
        assert!(!h.app.ui.palette_open);
        assert_eq!(h.app.sbox.recent.first().map(String::as_str), Some("parameters.change"));
        assert!(h.app.sbox.reveal.as_ref().is_some_and(|r| r.id == "parameters.change" && !r.preview));
    }

    #[test]
    fn control_command_search_rejects_a_typed_result_after_its_parameters_change() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let instance = json!({"module":"search","instance":0});
        let set = |length| json!({"node":"search/query","act":{"set":{"search":format!(r#"solid.box {{"length":{length},"height":5,"width":5}}"#)}},"instance":instance,"phase":"commit"});
        h.call_queued("ui.intent", set(5));
        let result = h.call("ui.describe", json!({"module":"search"}));
        let row = &result["result"]["modules"][0]["root"]["kind"]["group"]["children"][1]["kind"]["collection"]["window"]["rows"][0];
        let activate = json!({"node":row["actions"][0]["id"],"act":"activate","instance":instance,"phase":"commit"});
        let before = h.app.session.doc.features.len();
        let reply = h.call_queued("ui.intent", json!({"intents":[set(7),activate]})).0;
        assert_eq!(reply["result"]["results"][1]["outcome"], "unroutable");
        assert_eq!(h.app.session.doc.features.len(), before);
    }

    #[test]
    fn control_command_search_checks_commands_introduced_by_a_scoped_batch() {
        let mut h = crate::scenario::Harness::new();
        let instance = json!({"module":"search","instance":0});
        let reply = h.call(
            "ui.intent",
            json!({"allow_paths":[std::env::temp_dir()], "intents":[
                {"node":"search/query","instance":instance,"act":{"set":{"search":"file.insert_step"}},"phase":"commit"},
                {"node":"search/results/file.insert_step/run","instance":instance,"act":"activate","phase":"commit"}
            ]}),
        );
        assert!(reply["error"].as_str().unwrap().contains("changes the active design"), "{reply}");
        assert!(!h.app.ui.palette_open);
    }

    #[test]
    fn control_status_intent_replies_after_units_menu_toggles() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        h.frame();
        for open in [true, false] {
            let (req, rx) = ControlRequest::new("ui.intent", units_intent());
            assert!(matches!(handle(&mut h.app, &h.ctx, &req), Outcome::Deferred));
            assert!(rx.try_recv().is_err());
            assert_ne!(h.app.viewport.context_menu.is_some(), open);
            h.frame();
            let reply = rx.try_recv().unwrap();
            assert_eq!(h.app.viewport.context_menu.is_some(), open);
            assert_eq!(h.app.menu.target, crate::context_menu::Target::Units);
            let description = h.call("ui.describe", json!({"module":"status"}));
            assert_eq!(
                reply,
                json!({"ok":true,"result":{"frame":description["result"]["frame"],"results":[{"node":"status/units","outcome":"handled"}],"effects":[]}})
            );
            assert_eq!(description["result"]["modules"][0]["root"]["kind"]["group"]["children"][0]["kind"]["action"]["pressed"], open);
        }
    }

    #[test]
    fn control_scoped_intent_refuses_a_design_switch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.frame();
        let all = describe_before_paint(&h, true).to_string();
        // Any catalog action that loads a file or switches designs will do.
        let ids: Vec<String> = ["file.insert_step", "file.insert_mesh", "doc.open", "view.next_tab", "document.close"]
            .iter()
            .filter_map(|c| {
                let needle = format!(r#""command":{{"id":"{c}""#);
                let at = all.find(&needle)?;
                let start = all[..at].rfind(r#""id":"catalog/"#)? + 6;
                Some(all[start..start + all[start..].find('"')?].to_string())
            })
            .collect();
        let Some(node) = ids.first() else { panic!("no design-changing catalog action") };
        let intent = json!({"node":node,"instance":{"module":"catalog","instance":0},"act":"activate","phase":"commit",
            "allow_paths":[std::env::temp_dir().to_string_lossy()]});
        let reply = h.call("ui.intent", intent);
        assert!(reply.to_string().contains("changes the active design"), "{reply}");
    }

    /// New Design picked in the command search opens a tab, so a caller with folders can't run it
    /// among its intents: the ones after it would act on the new design.
    #[test]
    fn control_scoped_intent_refuses_new_design_from_the_search() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        h.frame();
        let front = h.app.session.document_id.clone();
        let instance = json!({"module": "search", "instance": 0});
        let intents = json!([
            {"node": "search/query", "act": {"set": {"search": "file.new"}}, "phase": "commit", "instance": instance},
            {"node": "search/results/file.new/run", "act": "activate", "phase": "commit", "instance": instance},
        ]);
        let scoped = json!({"intents": intents, "allow_paths": [std::env::temp_dir().to_string_lossy()]});
        let reply = h.call_queued("ui.intent", scoped).0;
        assert!(reply["error"].as_str().unwrap_or_default().contains("runs file.new, which changes the active design"), "{reply}");
        assert_eq!((h.app.docs.count(), &h.app.session.document_id), (1, &front));

        // The same intents from a caller without folders do open it.
        let reply = h.call_queued("ui.intent", json!({"intents": intents})).0;
        assert_eq!((&reply["ok"], h.app.docs.count()), (&json!(true), 2), "{reply}");
    }

    #[test]
    fn control_scoped_intent_applies_inside_its_request() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        h.frame();
        let folder = std::env::temp_dir();
        let mut params = units_intent();
        params["allow_paths"] = json!([folder.to_string_lossy()]);
        let (req, rx) = ControlRequest::new("ui.intent", params);
        assert!(matches!(handle(&mut h.app, &h.ctx, &req), Outcome::Deferred));
        // Applied before any later request can switch designs; answered after the frame.
        assert!(h.app.viewport.context_menu.is_some());
        assert!(rx.try_recv().is_err());
        assert_eq!(h.call("ui.describe", json!({"module":"status"}))["result"]["modules"][0]["visible"], true);
        h.frame();
        let reply = rx.try_recv().unwrap();
        assert_eq!(reply["result"]["results"], json!([{"node":"status/units","outcome":"handled"}]));
    }

    #[test]
    fn control_status_batch_rejects_stale_unknown_and_malformed_input() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        h.frame();
        let mut stale = units_intent();
        stale["instance"]["instance"] = json!(17);
        let mut unknown = units_intent();
        unknown["node"] = json!("status/missing");
        let reply = h.call_queued("ui.intent", json!({"intents":[stale,unknown]})).0;
        assert_eq!(reply["result"]["results"], json!([{"node":"status/units","outcome":"stale"},{"node":"status/missing","outcome":"unroutable"}]));
        assert_eq!(reply["result"]["effects"], json!([]));
        assert!(h.app.viewport.context_menu.is_none());
        for (field, bad) in [
            ("act", json!("bogus")),
            ("act", json!({"activate":null})),
            ("act", json!({"select":[[],"replace"]})),
            ("node", json!("//")),
            ("instance", json!(false)),
            ("phase", json!(null)),
            ("extra", json!(0)),
        ] {
            let mut malformed = units_intent();
            malformed[field] = bad;
            let reply = h.call("ui.intent", json!({"intents":[units_intent(),malformed]}));
            assert_eq!(reply["ok"], false, "{reply}");
            assert!(reply["error"].as_str().unwrap().contains(field), "{reply}");
            assert!(h.app.viewport.context_menu.is_none(), "malformed batch posted its first intent");
        }
    }

    #[test]
    fn control_status_intent_completes_on_minimized_and_headless_logic_ticks() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.status_bar = true;
        let (tx, requests) = std::sync::mpsc::channel();
        h.app.control_rx = Some(requests);
        for minimized in [Some(true), None] {
            let (req, rx) = ControlRequest::new("ui.intent", units_intent());
            tx.send(req).unwrap();
            let mut raw = egui::RawInput::default();
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().minimized = minimized;
            let _ = h.ctx.run_logic(&raw, |ctx| h.app.logic(ctx));
            if minimized.is_none() {
                assert!(rx.try_recv().is_err(), "give the presenter a frame to post its inputs");
                let _ = h.ctx.run_logic(&raw, |ctx| h.app.logic(ctx));
            }
            assert_eq!(rx.try_recv().unwrap()["result"]["results"][0]["outcome"], "handled");
            assert_eq!(h.app.viewport.context_menu.is_some(), minimized.is_some());
            assert_eq!(h.app.menu.target, crate::context_menu::Target::Units);
        }
    }

    /// A noninteractive force cannot override a person's in-progress save question.
    #[test]
    fn noninteractive_close_and_quit_leave_existing_save_prompts_untouched() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.save_prompt_one_at_a_time = false;
        h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        h.call("ui.documents", json!({"action": "new"}));
        h.app.run("parameters.add", json!({"name": "height", "expression": "24 mm"})).unwrap();
        assert_eq!(h.call("app.quit", json!({}))["result"]["asking"], true);
        let prompt = h.call("ui.documents", json!({}))["result"]["save_prompt"].clone();
        assert!(!prompt.is_null());
        for (method, params) in
            [("app.quit", json!({"ask": false, "force": true})), ("ui.documents", json!({"action": "close", "ask": false, "force": true}))]
        {
            assert_eq!(h.call(method, params)["ok"], false);
            assert!(!h.app.quit_requested && h.app.session.is_dirty());
            assert_eq!(h.call("ui.documents", json!({}))["result"]["save_prompt"], prompt);
        }
    }

    /// A `new` or `switch` that cannot be done is refused, not answered like one that was.
    #[test]
    fn document_new_and_switch_refuse_what_they_cannot_do() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        let original = h.app.session.document_id.clone();
        for params in [json!({"action": "switch"}), json!({"action": "switch", "index": 1}), json!({"action": "switch", "index": -1})] {
            let refused = h.call("ui.documents", params.clone());
            assert_eq!(refused["ok"], false, "{params}: {refused}");
            assert_eq!(h.app.session.document_id, original);
        }
        while h.app.docs.count() < crate::documents::MAX_OPEN {
            assert_eq!(h.call("ui.documents", json!({"action": "new"}))["ok"], true);
            h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        }
        let shown = h.app.session.document_id.clone();
        let refused = h.call("ui.documents", json!({"action": "new"}));
        assert_eq!(refused["ok"], false, "{refused}");
        assert_eq!(h.app.docs.count(), crate::documents::MAX_OPEN);
        assert_eq!(h.app.session.document_id, shown);
        assert_eq!(h.call("ui.documents", json!({"action": "switch", "index": 0}))["ok"], true);
        assert_eq!(h.app.session.document_id, original);
    }

    /// A refused cursor update must leave every setting unchanged.
    #[test]
    fn agent_cursor_rejects_invalid_speed_without_partial_changes() {
        let mut h = crate::scenario::Harness::new();
        let before = h.call("ui.agent_cursor", json!({}))["result"].clone();
        let show = !before["show"].as_bool().unwrap();
        let follow = !before["follow_camera"].as_bool().unwrap();
        for speed in [json!("bad"), json!(0), json!(6), Value::Null] {
            let refused = h.call("ui.agent_cursor", json!({"show": show, "follow_camera": follow, "speed": speed}));
            assert_eq!(refused["ok"], false, "{refused}");
            assert_eq!(h.call("ui.agent_cursor", json!({}))["result"], before);
        }
    }

    /// #3704: a bridged close must refuse a dirty tab atomically, including a background tab.
    #[test]
    fn noninteractive_document_close_refuses_dirty_tabs_without_a_prompt() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        let name = h.app.session.doc.name.clone();
        let original = h.app.session.document_id.clone();
        assert_eq!(h.call("ui.documents", json!({"action": "new"}))["ok"], true);
        let active = h.app.docs.active;
        let current = h.app.session.document_id.clone();
        let refused = h.call("ui.documents", json!({"action": "close", "index": 0, "ask": false}));
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(refused["error"].as_str().unwrap().contains(&name), "{refused}");
        assert_eq!(h.app.docs.count(), 2);
        assert_eq!(h.app.docs.active, active);
        assert_eq!(h.app.session.document_id, current);
        assert!(h.app.docs.closing.is_none());
        assert!(h.call("ui.documents", json!({}))["result"]["save_prompt"].is_null());
        assert!(h.app.docs.quitting.is_none());
        // A clean active tab closes without asking; the original dirty design remains.
        assert_eq!(h.call("ui.documents", json!({"action": "close", "ask": false}))["ok"], true);
        assert_eq!(h.app.docs.count(), 1);
        assert_eq!(h.app.session.document_id, original);
        assert!(h.app.session.is_dirty());
        assert_eq!(h.call("ui.documents", json!({"action": "close", "ask": false}))["ok"], false);
        assert!(h.app.docs.closing.is_none());
        assert_eq!(h.call("ui.documents", json!({"action": "close", "ask": false, "force": true}))["ok"], true);
        assert_ne!(h.app.session.document_id, original);
        assert!(!h.app.session.is_dirty());
        assert!(h.app.docs.closing.is_none());
    }

    /// Two designs, the one in front with unsaved work: a request that would drop that work and
    /// names no design is not run, and one that names the design behind neither. Named, the design
    /// in front is replaced as before, and the reply gives its new id. (#42238)
    #[test]
    fn unsaved_work_in_front_is_dropped_only_by_a_request_that_names_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-unnamed-loss-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let instance = json!({"module": "search", "instance": 0});
        // A result of the command search is clicked once its query is there.
        let search = |query: &str, result: &str| {
            let node = format!("search/results/{result}/run");
            let query = json!({"node": "search/query", "act": {"set": {"search": query}}, "phase": "commit", "instance": instance});
            json!({"intents": [query, {"node": node, "act": "activate", "phase": "commit", "instance": instance}]})
        };
        let requests = [
            ("engine.execute", step("file.revert_saved", json!({}))),
            ("engine.execute", step("document.close", json!({"discard": true}))),
            ("engine.script", json!({"commands": [step("file.revert_saved", json!({}))]})),
            ("ui.documents", json!({"action": "close", "ask": false, "force": true})),
            // An `index` that is no tab's is read as the tab in front.
            ("ui.documents", json!({"action": "close", "force": true, "index": "0"})),
            ("ui.documents", json!({"action": "close", "force": true, "index": -1})),
            // A script has no dry run, and a batch with such a step runs on the design itself.
            ("engine.script", json!({"discard": true, "commands": [step("file.revert_saved", json!({}))]})),
            ("engine.batch", json!({"discard": true, "commands": [step("file.revert_saved", json!({}))]})),
            ("ui.start", json!({"command": "file.revert_saved"})),
            ("ui.intent", search("file.revert_saved", "file.revert_saved")),
        ];
        for (method, params) in requests {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
            h.app.run("solid.box", boxed.clone()).unwrap();
            let behind = h.app.session.document_id.clone();
            h.app.run("file.new", json!({"name": "Front", "new_tab": true})).unwrap();
            h.app.run("solid.box", boxed.clone()).unwrap();
            h.app.run("file.save_as", json!({"path": dir.join("front.sc")})).unwrap();
            h.app.run("solid.box", boxed.clone()).unwrap();
            let front = h.app.session.document_id.clone();
            let kept = |h: &crate::scenario::Harness| {
                h.app.session.document_id == front && h.app.session.doc.features.len() == 2 && h.app.docs.count() == 2 && h.app.session.is_dirty()
            };

            let refused = h.call_queued(method, params.clone()).0;
            let why = refused["error"].as_str().unwrap_or_default().to_owned();
            assert!(why.starts_with(solidcraft_control::NOT_RUN) && why.contains("unsaved changes"), "{method} {params}: {refused}");
            assert!(why.contains(&front), "it names the design in front: {why}");
            assert!(kept(&h), "{method} {params}: the work in front is still there");

            // A batch that turns to a design first says which one it means. Its answer has the client
            // send the steps one by one, naming that design.
            let turns = json!([step("document.activate", json!({"document_id": behind})), step("file.revert_saved", json!({}))]);
            let answer = h.call_queued("engine.batch", json!({"commands": turns})).0;
            assert!(answer["error"].as_str().is_some_and(|e| e.contains("engine.batch unavailable:")), "{answer}");
            assert!(kept(&h), "nothing ran: {answer}");
            if method == "ui.documents" {
                continue;
            }
            assert!(why.contains("`document`"), "it says what to do: {why}");

            // One design named that is not in front: nothing replaces the one that is.
            let mut named = params.clone();
            named["document"] = json!(behind);
            let closes = params["command"] == "document.close";
            let other = h.call_queued(method, named.clone()).0;
            if closes {
                assert_eq!((other["ok"].as_bool(), h.app.docs.count()), (Some(true), 1), "the named one is closed: {other}");
                assert_eq!((&h.app.session.document_id, h.app.session.doc.features.len()), (&front, 2), "{other}");
                continue;
            }
            assert_eq!(other["ok"], false, "{method} {params}: {other}");
            assert!(kept(&h), "{method} {params}: {other}");
            let command = matches!(method, "engine.execute" | "command");
            if command {
                assert!(other["error"].as_str().unwrap_or_default().contains("switch to it first with document.activate"), "{other}");
            }

            named["document"] = json!(front);
            let done = h.call_queued(method, named).0;
            assert_eq!(done["ok"], true, "{method} {params}: {done}");
            assert_ne!(h.app.session.document_id, front, "{method} {params}");
            if !command {
                continue;
            }
            assert_eq!(done["result"]["document_id"], json!(h.app.session.document_id), "{method} {params}: {done}");
        }

        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A new design, a recovered or an imported one never takes the place of unsaved work: that stays
    /// open, whatever the request says, and the reply names both (#42238). A saved or an empty
    /// design is replaced, so a client can start over without naming it.
    #[test]
    fn a_design_started_over_unsaved_work_opens_beside_it() {
        let dir = std::env::temp_dir().join(format!("solidcraft-beside-{}", std::process::id()));
        let recovery = dir.join("recovery");
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let mut lost = solidcraft_engine_app::session();
        lost.execute("solid.box", &boxed).unwrap();
        let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
        assert!(saver.save(&lost).unwrap());
        drop(saver);
        let entry = solidcraft_engine::recovery::orphans(&recovery).pop().unwrap().id;
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let new = step("file.new", json!({}));
        let text = lost.doc.to_json();
        let requests = [
            ("engine.execute", new.clone(), 0),
            ("command", step("file.new", json!({"new_tab": false, "name": "Next"})), 0),
            ("engine.execute", json!({"command": "file.new", "params": {}, "param_check": "strict"}), 0),
            ("engine.execute", step("doc.recover", json!({"dir": recovery, "id": entry})), 1),
            ("document.import", json!({"text": text}), 1),
            ("engine.batch", json!({"commands": [new, step("solid.box", boxed.clone())]}), 1),
            ("engine.batch", json!({"commands": [new, step("solid.box", boxed.clone())], "param_check": "strict"}), 1),
            ("engine.script", json!({"commands": [new, step("solid.box", boxed.clone())]}), 1),
        ];
        for (method, params, features) in requests {
            for (saved, named) in [(false, false), (false, true), (true, true)] {
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                h.app.run("solid.box", boxed.clone()).unwrap();
                if saved {
                    h.app.run("file.save_as", json!({"path": dir.join("kept.sc")})).unwrap();
                    h.app.run("solid.box", boxed.clone()).unwrap();
                }
                let kept = h.app.session.document_id.clone();
                let (made, level) = (h.app.session.doc.features.len(), h.app.session.param_check);
                let mut params = params.clone();
                if named {
                    params["document"] = json!(kept);
                }
                let mut ids = vec![kept.clone()];
                // The second one opens beside the first new design once that has work of its own.
                for turn in 1..=2 {
                    let reply = h.call_queued(method, params.clone()).0;
                    assert_eq!(reply["ok"], true, "{method} {params}: {reply}");
                    assert_eq!(h.app.docs.count(), turn + 1, "{method} {params}: {reply}");
                    let result = if method == "engine.script" { &reply["result"][0] } else { &reply["result"] };
                    assert_eq!(result["document_id"], json!(h.app.session.document_id), "{method} {params}: {reply}");
                    assert_eq!(result["kept_open"]["document_id"], json!(ids.last()), "{method} {params}: {reply}");
                    assert_eq!(h.app.session.doc.features.len(), features, "{method} {params}: {reply}");
                    assert!(!ids.contains(&h.app.session.document_id));
                    ids.push(h.app.session.document_id.clone());
                    h.app.run("solid.box", boxed.clone()).unwrap();
                    if named {
                        params["document"] = json!(h.app.session.document_id);
                    }
                }
                let left = h.app.docs.background().find(|s| s.document_id == kept).unwrap();
                assert!(left.is_dirty() && left.doc.features.len() == made, "{method} {params}: as it was");
                assert_eq!(left.param_check, level, "{method} {params}: a request's own checking ends with it");
                assert_eq!(h.app.session.param_check, level, "{method} {params}");
            }
        }

        // Nothing to keep: an empty design, and a saved one, are replaced.
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        for _ in 0..2 {
            let reply = h.call_queued("engine.execute", new.clone()).0;
            assert_eq!((&reply["ok"], h.app.docs.count()), (&json!(true), 1), "{reply}");
            assert!(reply["result"]["kept_open"].is_null() && reply["result"]["warning"].is_null(), "{reply}");
        }
        h.app.run("solid.box", boxed.clone()).unwrap();
        h.app.run("file.save_as", json!({"path": dir.join("saved.sc")})).unwrap();
        assert_eq!(h.call_queued("engine.execute", new).0["ok"], true);
        assert_eq!((h.app.docs.count(), h.app.session.doc.features.len()), (1, 0));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The Undo list of `s`: each step's id, its label and the design it goes back to.
    pub(crate) fn undo_list(s: &Session) -> Vec<(String, String, String)> {
        s.undo.iter().map(|step| (format!("{:?}", step.id), step.label.clone(), step.doc.to_json())).collect()
    }

    /// `doc.recover` with `discard: true` as a batch's first step over unsaved work: the recovery entry
    /// goes when the batch stands. Taken back, the recovered work is in no tab, so the entry stays.
    #[test]
    fn a_batch_taken_back_keeps_the_recovery_entry_it_opened() {
        let dir = std::env::temp_dir().join(format!("solidcraft-beside-recover-{}", std::process::id()));
        let recovery = dir.join("recovery");
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let mut lost = solidcraft_engine_app::session();
        lost.execute("solid.box", &boxed).unwrap();
        let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
        assert!(saver.save(&lost).unwrap());
        drop(saver);
        let entries = || solidcraft_engine::recovery::orphans(&recovery);
        let entry = entries().pop().unwrap().id;
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let recover = step("doc.recover", json!({"dir": recovery, "id": entry, "discard": true}));
        let bad = step("solid.extrude", json!({"sketch": "none", "distance": 1}));
        let unsavable = step("file.save_as", json!({"path": dir.join("no-such-folder").join("a.sc")}));
        for (params, stands) in [
            (json!({"commands": [recover, bad]}), false),
            (json!({"commands": [recover], "discard": true}), false),
            (json!({"commands": [recover], "discard": true, "rollback": false}), false),
            (json!({"commands": [recover, unsavable]}), false),
            // Last: the entry is gone after it.
            (json!({"commands": [recover, step("solid.box", boxed.clone())]}), true),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", boxed.clone()).unwrap();
            let kept = h.app.session.document_id.clone();
            let reply = h.call_queued("engine.batch", params.clone()).0;
            assert_eq!(h.app.docs.count(), if stands { 2 } else { 1 }, "{params}: {reply}");
            assert_eq!(h.app.session.document_id == kept, !stands, "{params}: {reply}");
            assert_eq!(entries().len(), if stands { 0 } else { 1 }, "{params}: {reply}");
            assert_eq!(h.app.session.doc.features.len(), if stands { 2 } else { 1 }, "{params}: {reply}");
            assert!(reply["result"]["note"].is_null() && reply["result"]["recovery_kept"].is_null(), "{params}: {reply}");
            assert_eq!(h.app.session.checkpoints().count(), 0, "{params}: nothing is held on");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// While "save changes?" waits for one tab, a client's new design goes in before it, and out again
    /// after a dry run: the question stays about the design it was asked for, and its answer closes
    /// that one alone.
    #[test]
    fn a_close_question_stays_with_its_design_when_a_client_starts_one() {
        let dir = std::env::temp_dir().join(format!("solidcraft-close-question-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let new = json!({"command": "file.new", "params": {}});
        let own_tab = json!({"command": "file.new", "params": {"new_tab": true}});
        let steps = json!([new, {"command": "solid.box", "params": boxed}]);
        let bad = json!([new, {"command": "solid.extrude", "params": {"sketch": "none", "distance": 1}}]);
        for (method, params, stays) in [
            ("engine.execute", new.clone(), true),
            ("engine.execute", own_tab, true),
            ("engine.batch", json!({"commands": steps}), true),
            ("engine.batch", json!({"commands": steps, "discard": true}), false),
            ("engine.batch", json!({"commands": bad}), false),
            ("engine.execute", json!({"command": "doc.recover", "params": {"dir": dir, "id": "none"}}), false),
        ] {
            for answer in ["dont_save", "save", "cancel"] {
                let case = format!("{method} {params} {answer}");
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                let mut ids = Vec::new();
                for n in 0..3 {
                    if n > 0 {
                        h.app.run("file.new", json!({"new_tab": true})).unwrap();
                    }
                    h.app.run("solid.box", boxed.clone()).unwrap();
                    h.app.run("file.save_as", json!({"path": dir.join(format!("{n}.sc"))})).unwrap();
                    h.app.run("solid.box", boxed.clone()).unwrap();
                    ids.push(h.app.session.document_id.clone());
                }
                crate::documents::switch(&mut h.app, 0);
                crate::documents::close(&mut h.app, 2, false);
                h.frames(2);
                assert_eq!(h.app.docs.closing, Some(2), "{case}");
                let reply = h.call_queued(method, params.clone()).0;
                assert_eq!((h.app.docs.count(), h.app.docs.closing), if stays { (4, Some(3)) } else { (3, Some(2)) }, "{case}: {reply}");
                crate::documents::control(&mut h.app, &json!({"answer": answer}));
                for _ in 0..200 {
                    if h.app.docs.closing.is_none() {
                        break;
                    }
                    h.frames(1);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                assert_eq!(h.app.docs.closing, None, "{case}: answered");
                let open: Vec<_> = h.app.docs.background().chain([&h.app.session]).map(|s| s.document_id.clone()).collect();
                assert_eq!(open.contains(&ids[2]), answer == "cancel", "{case}: the one asked about");
                assert!(open.contains(&ids[0]) && open.contains(&ids[1]), "{case}: the others stay");
                assert_eq!(open.len(), if stays { 4 } else { 3 } - usize::from(answer != "cancel"), "{case}");
                for left in h.app.docs.background().chain([&h.app.session]).filter(|s| ids[..2].contains(&s.document_id)) {
                    assert!(left.is_dirty() && left.doc.features.len() == 2, "{case}: as it was");
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// With as many designs open as fit, a new one over unsaved work is not run, and the error says how
    /// to make room.
    #[test]
    fn with_no_room_for_a_tab_unsaved_work_stays_and_the_error_says_what_to_do() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        while h.app.docs.count() < crate::documents::MAX_OPEN {
            crate::documents::new_tab(&mut h.app);
        }
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new"})).unwrap();
        let (kept, undo) = (h.app.session.document_id.clone(), undo_list(&h.app.session));
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let new = step("file.new", json!({}));
        let text = solidcraft_engine_app::session().doc.to_json();
        for (method, params) in [
            ("engine.execute", new.clone()),
            ("engine.execute", step("doc.recover", json!({"id": "none"}))),
            ("document.import", json!({"text": text})),
            ("engine.batch", json!({"commands": [new]})),
            ("engine.script", json!({"commands": [new]})),
        ] {
            let reply = h.call_queued(method, params.clone()).0;
            let why = reply["error"].as_str().unwrap_or_default();
            assert!(why.starts_with(solidcraft_control::NOT_RUN) && why.contains("save it") && why.contains("`discard: true`"), "{method}: {reply}");
            assert_eq!((h.app.docs.count(), &h.app.session.document_id), (crate::documents::MAX_OPEN, &kept), "{method}: {reply}");
            assert!(h.app.session.is_dirty() && undo_list(&h.app.session) == undo, "{method}: {reply}");
        }
        // Saved, it is replaced as ever: no tab is needed.
        h.app.session.mark_saved();
        assert_eq!(h.call_queued("engine.execute", new).0["ok"], true);
        assert_eq!(h.app.docs.count(), crate::documents::MAX_OPEN);
    }

    /// A caller limited to its folders: its new design over unsaved work opens a tab too, and that opens
    /// no way to a design left open outside its folders.
    #[test]
    fn a_folder_limited_callers_new_design_opens_beside_and_reaches_no_other() {
        let base = vfs::temp_dir().join(format!("solidcraft-beside-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (own, other) = (base.join("own"), base.join("other"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let step = |command: &str, params: Value| json!({"command": command, "params": params, "allow_paths": [own.to_string_lossy()]});
        for (folder, inside) in [(&own, true), (&other, false)] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", boxed.clone()).unwrap();
            h.app.run("file.save_as", json!({"path": folder.join("a.sc")})).unwrap();
            h.app.run("solid.box", boxed.clone()).unwrap();
            let kept = h.app.session.document_id.clone();
            let plain = h.call_queued("engine.execute", step("file.new", json!({}))).0;
            assert_eq!(plain["ok"], json!(inside), "{plain}");
            if !inside {
                assert_eq!(h.app.docs.count(), 1, "{plain}");
                assert_eq!(h.call_queued("engine.execute", step("file.new", json!({"new_tab": true}))).0["ok"], true);
            }
            assert_eq!(h.app.docs.count(), 2);
            for (method, mut params) in
                [("engine.execute", step("parameters.list", json!({}))), ("document.inspect", json!({"allow_paths": [own.to_string_lossy()]}))]
            {
                params["document"] = json!(kept);
                let reply = h.call_queued(method, params).0;
                assert_eq!(reply["ok"], json!(inside), "{method}: {reply}");
            }
            let shown = h.call_queued("engine.execute", step("document.activate", json!({"document_id": kept}))).0;
            assert_eq!(shown["ok"], json!(inside), "{shown}");
            let left = h.app.docs.background().chain([&h.app.session]).find(|s| s.document_id == kept).unwrap();
            assert!(left.is_dirty() && left.doc.features.len() == 2);
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    /// A batch over unsaved work that starts with a new design leaves no tab when nothing of it is to
    /// stay. A new design later in a batch, a script or the command search can't change tabs, so it
    /// is not run over unsaved work, the batch's own included (#42238).
    #[test]
    fn a_batch_over_unsaved_work_is_taken_back_whole() {
        let dir = std::env::temp_dir().join(format!("solidcraft-beside-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let new = step("file.new", json!({}));
        let boxed = step("solid.box", json!({"length": 5, "width": 5, "height": 5, "operation": "new"}));
        let bad = step("solid.extrude", json!({"sketch": "none", "distance": 1}));
        let unsavable = step("file.save_as", json!({"path": dir.join("no-such-folder").join("a.sc")}));
        let instance = json!({"module": "search", "instance": 0});
        let line = "file.new {}";
        let node = format!("search/results/{}/run", crate::modules::command_search::typed_key(line, "file.new"));
        let typed = json!({"intents": [
            {"node": "search/query", "act": {"set": {"search": line}}, "phase": "commit", "instance": instance},
            {"node": node, "act": "activate", "phase": "commit", "instance": instance},
        ]});
        for (method, params, refused) in [
            ("engine.batch", json!({"commands": [new, boxed, bad]}), false),
            ("engine.batch", json!({"commands": [new, boxed, step("no.such.command", json!({}))]}), false),
            ("engine.batch", json!({"commands": [new, boxed], "discard": true}), false),
            ("engine.batch", json!({"commands": [new, boxed, unsavable]}), false),
            // The design to recover is not there.
            ("engine.batch", json!({"commands": [step("doc.recover", json!({"id": "none"})), boxed]}), false),
            ("engine.script", json!({"commands": [step("doc.recover", json!({"id": "none"})), boxed]}), false),
            ("engine.execute", step("doc.recover", json!({"id": "none"})), false),
            ("engine.batch", json!({"commands": [boxed, new]}), true),
            ("engine.batch", json!({"commands": [new, boxed, new]}), true),
            ("ui.intent", typed, true),
        ] {
            let mut h = crate::scenario::Harness::new();
            h.app.home.open = false;
            h.app.run("solid.box", boxed["params"].clone()).unwrap();
            let kept = h.app.session.document_id.clone();
            let undo = undo_list(&h.app.session);
            let reply = h.call_queued(method, params.clone()).0;
            h.frames(2);
            assert_eq!(reply.to_string().contains("not run: `file.new`"), refused, "{method} {params}: {reply}");
            assert_eq!((h.app.docs.count(), &h.app.session.document_id), (1, &kept), "{method} {params}: {reply}");
            assert!(h.app.session.is_dirty() && h.app.session.doc.features.len() == 1, "{method} {params}: {reply}");
            assert_eq!(undo_list(&h.app.session), undo, "{method} {params}: {reply}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A page that embeds the app shows no tabs, so a design left open there would be out of sight: a
    /// new design is not run over unsaved work. The page keeps the designs, so its import replaces
    /// the open one as before.
    #[test]
    fn without_tabs_a_new_design_is_not_run_over_unsaved_work() {
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let text = solidcraft_engine_app::session().doc.to_json();
        let new = json!({"command": "file.new", "params": {}});
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.embed_editor = true;
        h.app.run("solid.box", boxed).unwrap();
        for (method, params) in [("engine.execute", new.clone()), ("engine.batch", json!({"commands": [new]}))] {
            let reply = h.call_queued(method, params).0;
            let why = reply["error"].as_str().unwrap_or_default();
            assert!(why.starts_with(solidcraft_control::NOT_RUN) && why.contains("save it first"), "{method}: {reply}");
            assert_eq!((h.app.docs.count(), h.app.session.doc.features.len()), (1, 1), "{method}: {reply}");
        }
        let reply = h.call_queued("document.import", json!({"text": text})).0;
        assert_eq!((&reply["ok"], h.app.docs.count(), h.app.session.doc.features.len()), (&json!(true), 1, 0), "{reply}");
    }

    /// A batch that puts another design in the tab and then fails leaves the design as it was, with
    /// its own file: the next save goes there, not over the other design's file (#42257).
    #[test]
    fn a_batch_taken_back_leaves_the_design_its_file() {
        let dir = std::env::temp_dir().join(format!("solidcraft-batch-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (own, other, recovery) = (dir.join("a.sc"), dir.join("c.sc"), dir.join("recovery"));
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let mut lost = solidcraft_engine_app::session();
        lost.execute("solid.box", &boxed).unwrap();
        lost.execute("file.save_as", &json!({"path": other})).unwrap();
        lost.execute("solid.box", &boxed).unwrap();
        let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
        assert!(saver.save(&lost).unwrap());
        drop(saver);
        let entry = solidcraft_engine::recovery::orphans(&recovery).pop().unwrap().id;
        let held = std::fs::read(&other).unwrap();

        for step in [json!({"command": "file.new", "params": {}}), json!({"command": "doc.recover", "params": {"dir": recovery, "id": entry}})] {
            let mut h = crate::scenario::Harness::new();
            h.app.run("solid.box", boxed.clone()).unwrap();
            h.app.run("file.save_as", json!({"path": own})).unwrap();
            h.app.run("solid.box", boxed.clone()).unwrap();
            let failing = json!({"command": "solid.extrude", "params": {"sketch": "none", "distance": 1}});
            let reply = h.call("engine.batch", json!({"commands": [step, failing]}));
            assert_eq!((&reply["result"]["rolled_back"], &reply["result"]["completed"]), (&json!(true), &json!(1)), "{reply}");
            assert_eq!((h.app.session.path.as_deref(), h.app.session.is_dirty()), (own.to_str(), true), "{step}");
            h.app.run("file.save", json!({})).unwrap();
            assert_eq!(std::fs::read(&other).unwrap(), held, "{step}: the other design's file is as it was");
            let mut read = solidcraft_engine_app::session();
            read.execute("doc.open", &json!({"path": own})).unwrap();
            assert_eq!(read.doc.features.len(), 2, "{step}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A batch over an empty or a saved design that recovers a design with `discard` and is then taken
    /// back keeps the recovery copy: the recovered work is in no tab, so the copy is all there is of it.
    #[test]
    fn a_batch_taken_back_over_an_empty_or_saved_design_keeps_the_recovery_copy() {
        let dir = std::env::temp_dir().join(format!("solidcraft-batch-recovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let boxed = json!({"length": 5, "width": 5, "height": 5, "operation": "new"});
        let step = |command: &str, params: Value| json!({"command": command, "params": params});
        let mut wrong = Vec::new();
        for saved in [false, true] {
            for (how, stands) in
                [("a failing step", false), ("a dry run", false), ("a dry run read first", false), ("recovered second", false), ("stands", true)]
            {
                let recovery = dir.join(format!("{saved}-{how}"));
                let mut lost = solidcraft_engine_app::session();
                lost.execute("solid.box", &boxed).unwrap();
                let mut saver = solidcraft_engine::recovery::Autosaver::new(&recovery, std::time::Duration::ZERO).unwrap();
                assert!(saver.save(&lost).unwrap());
                drop(saver);
                let entries = || solidcraft_engine::recovery::orphans(&recovery);
                let entry = entries().pop().unwrap().id;
                let recover = step("doc.recover", json!({"dir": recovery, "id": entry, "discard": true}));
                let bad = step("solid.extrude", json!({"sketch": "none", "distance": 1}));
                let params = match how {
                    "a failing step" => json!({"commands": [recover, bad]}),
                    "a dry run" => json!({"commands": [recover], "discard": true}),
                    "a dry run read first" => json!({"commands": [recover], "dry_run": true}),
                    "recovered second" => json!({"commands": [step("doc.info", json!({})), recover, bad]}),
                    _ => json!({"commands": [recover, step("solid.box", boxed.clone())]}),
                };
                let mut h = crate::scenario::Harness::new();
                h.app.home.open = false;
                if saved {
                    h.app.run("solid.box", boxed.clone()).unwrap();
                    h.app.run("file.save_as", json!({"path": dir.join("own.sc")})).unwrap();
                }
                let reply = h.call_queued("engine.batch", params).0;
                let features = h.app.session.doc.features.len();
                // A dry run's client puts the design back itself: the recovered one is still shown here.
                let back = if how.starts_with("a dry run") { 1 } else { usize::from(saved) };
                if (entries().len(), features) != if stands { (0, 2) } else { (1, back) } {
                    wrong.push(format!("saved {saved}, {how}: {} copies, {features} features, {reply}", entries().len()));
                }
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// #35440: `document.export` and `document.saved` act on a design in a background tab when
    /// given its `document`, and the shown tab stays shown.
    #[test]
    fn export_and_saved_reach_a_design_in_a_background_tab() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        let background = h.app.session.document_id.clone();
        assert_eq!(h.call("ui.documents", json!({"action": "new"}))["ok"], true);
        let shown = h.app.session.document_id.clone();
        assert_ne!(shown, background);
        let kept = h.call_queued("document.export", json!({"document": background})).0;
        assert_eq!(kept["ok"], true, "{kept}");
        // The background design's, not the shown one's: its parameter is in the text.
        assert_ne!(kept["result"]["document_id"], json!(shown));
        assert!(kept["result"]["text"].as_str().is_some_and(|text| text.contains("width")), "{kept}");
        assert_eq!(kept["result"]["dirty"], true);
        let revision = kept["result"]["revision"].clone();
        let saved = h.call_queued("document.saved", json!({"document": background, "revision": revision})).0;
        assert_eq!(saved["ok"], true, "{saved}");
        assert_eq!(saved["result"]["dirty"], false);
        assert_eq!(h.app.session.document_id, shown, "the shown tab stayed");
    }

    /// Hostile close indices never fall back to the active tab, even with force.
    #[test]
    fn noninteractive_document_close_checks_the_target_before_changes() {
        let mut h = crate::scenario::Harness::new();
        let id = h.app.session.document_id.clone();
        for index in [json!(-1), json!(1), json!(1.5), json!("0"), json!(u64::MAX)] {
            let reply = h.call("ui.documents", json!({"action": "close", "index": index, "ask": false, "force": true}));
            assert_eq!(reply["ok"], false, "{index}: {reply}");
            assert_eq!(h.app.session.document_id, id);
            assert!(h.app.docs.closing.is_none());
        }
    }

    /// A noninteractive quit names dirty designs and leaves every tab and prompt untouched.
    #[test]
    fn noninteractive_quit_refuses_dirty_designs_but_force_and_clean_quit_work() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        let name = h.app.session.doc.name.clone();
        h.call("ui.documents", json!({"action": "new"}));
        let id = h.app.session.document_id.clone();
        let active = h.app.docs.active;
        let refused = h.call("app.quit", json!({"ask": false}));
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(refused["error"].as_str().unwrap().contains(&name), "{refused}");
        assert_eq!(h.app.session.document_id, id);
        assert_eq!(h.app.docs.active, active);
        assert_eq!(h.app.docs.count(), 2);
        assert!(!h.app.quit_requested);
        assert!(h.app.docs.closing.is_none());
        assert!(h.call("ui.documents", json!({}))["result"]["save_prompt"].is_null());
        assert!(h.app.docs.quitting.is_none());
        assert_eq!(h.call("app.quit", json!({"ask": false, "force": true}))["result"]["quitting"], true);
        assert!(h.app.quit_requested);
        let mut clean = crate::scenario::Harness::new();
        assert_eq!(clean.call("app.quit", json!({"ask": false}))["result"]["quitting"], true);
        assert!(clean.app.docs.closing.is_none());
        // Existing callers retain the interactive prompt unless they explicitly opt out.
        let mut legacy = crate::scenario::Harness::new();
        legacy.app.run("parameters.add", json!({"name": "width", "expression": "12 mm"})).unwrap();
        assert_eq!(legacy.call("app.quit", json!({}))["result"]["asking"], true);
        assert!(!legacy.app.quit_requested);
    }

    pub(crate) fn joint_drive_design() -> (crate::scenario::Harness, u64, u64) {
        let mut h = crate::scenario::Harness::new();
        for (name, x) in [("Frame", 0), ("Arm", 30), ("Follower", 60)] {
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            h.app.run("component.create", json!({"name": name})).unwrap();
            h.app.run("solid.box", json!({"length": 20, "width": 10, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": "Frame:1", "grounded": true})).unwrap();
        let hinge = |app: &mut crate::SolveApp, b: &str| {
            app.run("joint.as_built", json!({"type": "revolute", "a": "Frame:1", "b": b, "limits": [[0, 90]]})).unwrap()["joint"].as_u64().unwrap()
        };
        let arm = hinge(&mut h.app, "Arm:1");
        let follower = hinge(&mut h.app, "Follower:1");
        (h, arm, follower)
    }

    fn send_joint_drive(
        h: &mut crate::scenario::Harness,
        socket: Option<&std::sync::Arc<()>>,
        params: serde_json::Value,
    ) -> std::sync::mpsc::Receiver<serde_json::Value> {
        let (mut req, reply) = super::ControlRequest::new("control.joint_drive", params);
        req.connection = socket.map(std::sync::Arc::downgrade);
        assert!(req.ticket.take());
        h.app.run_control(&h.ctx, req);
        reply
    }

    fn joint_drive(h: &mut crate::scenario::Harness, socket: &std::sync::Arc<()>, params: serde_json::Value) -> serde_json::Value {
        send_joint_drive(h, Some(socket), params).try_recv().unwrap()
    }

    fn begin_joint_drive(h: &mut crate::scenario::Harness, socket: &std::sync::Arc<()>, joint: u64) -> u64 {
        let document_id = h.app.session.document_id.clone();
        let r = joint_drive(h, socket, json!({"action": "begin", "document_id": document_id, "joint": joint}));
        assert_eq!(r["ok"], true, "{r}");
        r["result"]["movement"].as_u64().unwrap()
    }

    fn joint_angle(h: &mut crate::scenario::Harness, joint: u64) -> f64 {
        h.app.run("joint.inspect", json!({"joint": joint})).unwrap()["joints"][0]["values"][0]["value"].as_f64().unwrap()
    }

    pub(crate) fn assert_local_editor_interrupts_joint_drive(
        h: &mut crate::scenario::Harness,
        joint: u64,
        open_editor: impl FnOnce(&mut crate::SolveApp),
    ) {
        let client = std::sync::Arc::new(());
        let angle = joint_angle(h, joint);
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        let source = h.app.session.doc.clone();
        let document_id = h.app.session.document_id.clone();
        let movement = begin_joint_drive(h, &client, joint);
        let r = joint_drive(h, &client, json!({"action": "update", "movement": movement, "value": 30}));
        assert_eq!(r["result"]["values"][0]["value"], 30.0, "{r}");
        assert!(h.app.preview.active);

        let revision = h.app.session.revision;
        open_editor(&mut h.app);
        assert_eq!(h.app.session.revision, revision, "opening the editor preserves the session revision");
        h.app.drain_control(&h.ctx);
        assert!(!h.app.control_joint_drive.active() && !h.app.preview.active);
        let finish = joint_drive(h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(finish["ok"], false, "{finish}");
        let begin = joint_drive(h, &client, json!({"action": "begin", "document_id": document_id, "joint": joint}));
        assert_eq!(begin["ok"], false, "{begin}");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &source));
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert_eq!(joint_angle(h, joint), angle);
    }

    #[test]
    fn external_joint_drive_commits_one_undo_including_its_linked_joint() {
        let (mut h, arm, follower) = joint_drive_design();
        h.app.run("joint.motion_link", json!({"a": arm, "b": follower, "ratio": 0.5})).unwrap();
        let client = std::sync::Arc::new(());
        let source = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let movement = begin_joint_drive(&mut h, &client, arm);
        for (requested, reached) in [(15.0, 15.0), (30.0, 30.0), (120.0, 90.0)] {
            let r = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": requested}));
            assert_eq!(r["ok"], true, "{r}");
            assert_eq!(r["result"]["values"][0]["value"], reached, "{r}");
            assert!(h.app.preview.active && !h.app.preview.replaced.is_empty());
            assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &source));
            assert_eq!(h.app.session.undo.len(), undo);
            assert_eq!(joint_angle(&mut h, arm), 0.0);
        }
        let rejected = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": 1e12}));
        assert_eq!(rejected["ok"], false, "{rejected}");
        assert!(h.app.preview.active);
        h.app.status_undo = true;
        let finish = joint_drive(&mut h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(finish, json!({"ok": true, "result": {"changed": true}}));
        assert!(!h.app.preview.active);
        assert!(!h.app.status_undo);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert_eq!((joint_angle(&mut h, arm), joint_angle(&mut h, follower)), (90.0, 45.0));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!((joint_angle(&mut h, arm), joint_angle(&mut h, follower)), (0.0, 0.0));
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!((joint_angle(&mut h, arm), joint_angle(&mut h, follower)), (90.0, 45.0));
    }

    #[test]
    fn external_joint_drive_cancel_and_unchanged_finish_leave_redo() {
        let (mut h, arm, _) = joint_drive_design();
        h.app.run("joint.drive", json!({"joint": arm, "value": 15})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        let client = std::sync::Arc::new(());
        let start = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        let movement = begin_joint_drive(&mut h, &client, arm);
        let r = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": 45}));
        assert_eq!(r["ok"], true, "{r}");
        let r = joint_drive(&mut h, &client, json!({"action": "cancel", "movement": movement}));
        assert_eq!(r, json!({"ok": true, "result": {"cancelled": true}}));
        assert!(!h.app.preview.active);
        let movement = begin_joint_drive(&mut h, &client, arm);
        let r = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": 0}));
        assert_eq!(r["ok"], true, "{r}");
        let r = joint_drive(&mut h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(r, json!({"ok": true, "result": {"changed": false}}));
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &start));
        assert_eq!(h.app.session.redo.len(), 1);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(joint_angle(&mut h, arm), 15.0);
    }

    #[test]
    fn external_joint_drive_ends_when_ui_set_changes_visibility() {
        let (mut h, arm, _) = joint_drive_design();
        h.app.run("joint.drive", json!({"joint": arm, "value": 15})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        let source = h.app.session.doc.clone();
        let revision = h.app.session.revision;
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        assert_eq!(history.1, 1);
        let client = std::sync::Arc::new(());
        let movement = begin_joint_drive(&mut h, &client, arm);
        let r = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": 45}));
        assert_eq!(r["result"]["values"][0]["value"], 45.0, "{r}");
        assert!(h.app.preview.active);
        let body = h.app.preview.replaced.first().unwrap().clone();

        let hidden = h.app.session.visibility.hidden_bodies.clone();
        let r = h.call("ui.set", json!({"hiddenBodies": hidden}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(h.app.control_joint_drive.active() && h.app.preview.active);
        let show_grid = !h.app.ui.show_grid;
        let r = h.call("ui.set", json!({"showGrid": show_grid}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(h.app.ui.show_grid, show_grid);
        assert!(h.app.control_joint_drive.active() && h.app.preview.active);

        let r = h.call("ui.set", json!({"hiddenBodies": [body]}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(!h.app.control_joint_drive.active() && !h.app.preview.active);
        assert!(h.app.session.visibility.hidden_bodies.contains(&body));
        let finish = joint_drive(&mut h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(finish["ok"], false, "{finish}");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &source));
        assert_eq!(h.app.session.revision, revision);
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        assert_eq!(joint_angle(&mut h, arm), 0.0);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(joint_angle(&mut h, arm), 15.0);
    }

    #[test]
    fn ui_set_tracks_hidden_joint_origins_by_name() {
        let mut h = crate::scenario::Harness::new();
        let before = h.app.session.visibility.clone();
        let reply = h.call("ui.set", json!({"hiddenJointOrigins":["Pin", "Socket"]}));
        assert_eq!(reply["ok"], true, "{reply}");
        let hidden = h.app.session.visibility.clone();
        assert_eq!(hidden.hidden_joint_origins, ["Pin", "Socket"]);
        assert!(!super::same_visibility(&before, &hidden));
        let reply = h.call("ui.set", json!({"hiddenJointOrigins":["Socket", "Pin", "Socket"]}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(super::same_visibility(&hidden, &h.app.session.visibility));
    }

    #[test]
    fn external_joint_drive_survives_reordered_and_repeated_visibility_items() {
        let (mut h, arm, follower) = joint_drive_design();
        let r = h.call(
            "ui.set",
            json!({
                "hiddenFolders": ["c0/sketches", "c0/bodies"],
                "hiddenBodies": ["Body1", "Body2"],
                "hiddenOrigin": ["X", "Y"],
                "hiddenSketches": [100, 200], "shownSketches": [100, 200],
                "hiddenJoints": [arm, follower], "hiddenProfiles": [100, 200],
                "shownDims": [100, 200], "lockedBodies": ["Body1", "Body2"]
            }),
        );
        assert_eq!(r["ok"], true, "{r}");
        let client = std::sync::Arc::new(());
        let movement = begin_joint_drive(&mut h, &client, arm);
        let r = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": 45}));
        assert_eq!(r["result"]["values"][0]["value"], 45.0, "{r}");

        let r = h.call("ui.set", json!({"showSketches": false}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(h.app.control_joint_drive.active() && h.app.preview.active);
        let r = h.call(
            "ui.set",
            json!({
                "hiddenFolders": ["c0/sketches", "c0/bodies", "c0/sketches"],
                "hiddenBodies": ["Body2", "Body1", "Body2"],
                "hiddenOrigin": ["Y", "X", "Y"],
                "hiddenSketches": [200, 100, 200], "shownSketches": [200, 100, 200],
                "hiddenJoints": [follower, arm, follower], "hiddenProfiles": [200, 100, 200],
                "shownDims": [200, 100, 200], "lockedBodies": ["Body2", "Body1", "Body2"]
            }),
        );
        assert_eq!(r["ok"], true, "{r}");
        assert!(h.app.control_joint_drive.active() && h.app.preview.active);
        assert_eq!(joint_angle(&mut h, arm), 0.0);
        let finish = joint_drive(&mut h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(finish, json!({"ok": true, "result": {"changed": true}}));
        assert_eq!(joint_angle(&mut h, arm), 45.0);
    }

    #[test]
    fn external_joint_drive_ends_on_disconnect_or_tab_leave_and_checks_the_owner() {
        let (mut h, arm, _) = joint_drive_design();
        let client = std::sync::Arc::new(());
        let other = std::sync::Arc::new(());
        let invalid = json!({"action": "begin", "document_id": "stale", "joint": arm});
        assert_eq!(joint_drive(&mut h, &client, invalid)["ok"], false);
        let document_id = h.app.session.document_id.clone();
        let internal = send_joint_drive(&mut h, None, json!({"action": "begin", "document_id": document_id, "joint": arm}));
        assert_eq!(internal.try_recv().unwrap()["ok"], false);

        let movement = begin_joint_drive(&mut h, &client, arm);
        let update = json!({"action": "update", "movement": movement, "value": 30});
        let finish = json!({"action": "finish", "movement": movement});
        assert_eq!(joint_drive(&mut h, &other, update.clone())["ok"], false);
        assert_eq!(joint_drive(&mut h, &client, update)["ok"], true);
        assert_eq!(joint_drive(&mut h, &other, finish.clone())["ok"], false);
        assert!(h.app.preview.active);
        drop(client);
        h.app.drain_control(&h.ctx);
        assert!(!h.app.control_joint_drive.active() && !h.app.preview.active);
        assert_eq!(joint_angle(&mut h, arm), 0.0);

        let movement = begin_joint_drive(&mut h, &other, arm);
        let finish = json!({"action": "finish", "movement": movement});
        let r = joint_drive(&mut h, &other, json!({"action": "update", "movement": movement, "value": 15}));
        assert_eq!(r["ok"], true, "{r}");
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        crate::documents::switch(&mut h.app, 0);
        assert_eq!(h.app.session.document_id, document_id);
        assert_eq!(joint_drive(&mut h, &other, finish)["ok"], false);
        assert!(!h.app.preview.active);
        assert_eq!(joint_angle(&mut h, arm), 0.0);
    }

    #[test]
    fn external_joint_drive_discards_worker_after_a_separate_joint_edit() {
        let (mut h, arm, independent_joint) = joint_drive_design();
        let client = std::sync::Arc::new(());
        let movement = begin_joint_drive(&mut h, &client, arm);
        let source_undo = h.app.session.undo.len();
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        let working = send_joint_drive(&mut h, Some(&client), json!({"action": "update", "movement": movement, "value": 45}));
        assert_eq!(working.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
        h.app.run("joint.drive", json!({"joint": independent_joint, "value": 15})).unwrap();
        h.app.drain_control(&h.ctx);
        assert_eq!(working.try_recv().unwrap()["ok"], false);
        let finish = joint_drive(&mut h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(finish["ok"], false, "{finish}");
        assert!(!h.app.preview.active);
        assert_eq!(h.app.session.undo.len(), source_undo + 1);
        assert_eq!((joint_angle(&mut h, arm), joint_angle(&mut h, independent_joint)), (0.0, 15.0));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(joint_angle(&mut h, independent_joint), 0.0);
    }

    #[test]
    fn external_joint_drive_ends_when_local_move_handles_open() {
        let (mut h, arm, _) = joint_drive_design();
        let occurrence = h.app.session.doc.assembly.joints.iter().find(|joint| joint.id == arm).unwrap().b.occurrence;
        h.app.run("select.set", json!({"items": [{"type": "occurrence", "path": [occurrence]}]})).unwrap();
        let client = std::sync::Arc::new(());
        let movement = begin_joint_drive(&mut h, &client, arm);
        let r = joint_drive(&mut h, &client, json!({"action": "update", "movement": movement, "value": 30}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(h.app.preview.active);
        // Move, then the Move/Copy panel's Joint Handles button.
        h.app.start("occurrence.move");
        crate::dialogs_move::ask_handles(h.app.dialog.as_mut().unwrap());
        crate::joint_handles::sync(&mut h.app);
        assert!(h.app.viewport.joint_handles.is_some());
        let r = joint_drive(&mut h, &client, json!({"action": "finish", "movement": movement}));
        assert_eq!(r["ok"], false, "{r}");
        assert!(!h.app.preview.active);
        let document_id = h.app.session.document_id.clone();
        let r = joint_drive(&mut h, &client, json!({"action": "begin", "document_id": document_id, "joint": arm}));
        assert_eq!(r["ok"], false, "{r}");
        assert_eq!(joint_angle(&mut h, arm), 0.0);
    }

    /// The control channel reads the solved joint pose the preview shows: the angle a limited
    /// hinge reached, and the joint a motion link moved with it (#19437).
    #[test]
    fn the_control_channel_reports_the_solved_joint_pose_of_a_preview() {
        let (mut h, arm, follower) = joint_drive_design();
        h.app.run("joint.motion_link", json!({"a": arm, "b": follower, "ratio": 0.5})).unwrap();
        let source = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();

        // Nothing is previewed: the reply says so.
        let empty = h.call("control.joint_pose", json!({}));
        assert_eq!(empty["ok"], true, "{empty}");
        assert_eq!(empty["result"]["pose"], Value::Null, "{empty}");

        // Drive Joints asks for more than the hinge allows.
        h.app.start("joint.drive");
        h.frames(4);
        let Some(d) = h.app.dialog.as_mut() else { panic!("the drive dialog") };
        if let crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Drive { values, .. }) = &mut d.kind {
            values[0] = "120 deg".into();
        }
        h.frames(2);
        // The preview runs on a worker thread: wait for it as the other preview tests do.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.preview.busy {
            assert!(std::time::Instant::now() < deadline, "the drive preview did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.frame();
        }
        assert!(h.app.preview.active, "the viewport shows the pose");

        let r = h.call("control.joint_pose", json!({}));
        assert_eq!(r["ok"], true, "{r}");
        let pose = &r["result"]["pose"];
        assert_eq!(pose["source"], "joint.drive", "{r}");
        // The hinge reached its limit, and the follower came with it.
        let angle = |joint: u64| {
            pose["joints"]
                .as_array()
                .and_then(|joints| joints.iter().find(|j| j["joint"] == joint))
                .and_then(|j| j["values"].as_array())
                .and_then(|values| values.first())
                .map(|v| (v["value"].as_f64().unwrap(), v["unit"].as_str().unwrap().to_string()))
        };
        assert_eq!(angle(arm), Some((90.0, "deg".to_string())), "{r}");
        assert_eq!(angle(follower), Some((45.0, "deg".to_string())), "{r}");

        // Reading again changes nothing: no undo step, no new design.
        let again = h.call("control.joint_pose", json!({}));
        assert_eq!(again["result"]["pose"], *pose, "{again}");
        assert!(std::sync::Arc::ptr_eq(&h.app.session.doc, &source));
        assert_eq!(h.app.session.undo.len(), undo);
        assert_eq!(joint_angle(&mut h, arm), 0.0, "the preview does not change the design");
    }

    #[test]
    fn external_joint_drive_ends_when_the_sketch_plane_editor_opens() {
        let (mut h, arm, _) = joint_drive_design();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        let sketch = h.app.session.active_sketch.unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [20, 10]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        assert_local_editor_interrupts_joint_drive(&mut h, arm, |app| {
            crate::browser::redefine_sketch(app, sketch);
            assert_eq!(app.tree.redefine, Some(sketch));
            assert!(app.dialog.is_none() && app.session.active_sketch.is_none());
        });
    }

    fn panel_command_app() -> crate::SolveApp {
        use crate::panel_runtime::*;
        let h = PanelMountHarness::new(false).unwrap();
        let catalogue = solidcraft_engine::panels::fixture_command_catalogue(h.runtime.layout().registry()).unwrap();
        let mut app = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        app.enable_panel_runtime(h.runtime, Box::<FakeAppPanelServices>::default()).unwrap();
        app.panel_runtime_mut().unwrap().set_command_adapters(Box::new(catalogue), Box::new(FakeNativeAdapter::new(false))).unwrap();
        app.enable_universal_panel_host(HostOptions::default()).unwrap();
        prepare_panel_commands(&mut app);
        app
    }
    fn prepare_panel_commands(app: &mut crate::SolveApp) {
        use solidcraft_engine::panels::{LogicalRect, Point, Size};
        let capacity = LogicalRect { origin: Point { x: 0.0, y: 0.0 }, size: Size { width: 1400.0, height: 1000.0 } };
        app.panel_runtime.as_mut().unwrap().prepare_host(&app.session, capacity).unwrap();
    }
    fn panel_control(app: &mut crate::SolveApp, method: &str, params: serde_json::Value) -> serde_json::Value {
        let (request, _) = super::ControlRequest::new(method, params);
        match super::handle(app, &egui::Context::default(), &request) {
            super::Outcome::Done(reply) => reply,
            _ => panic!("unexpected screenshot"),
        }
    }
    fn panel_steps() -> Vec<serde_json::Value> {
        vec![
            json!({"command":"panel.open","params":{"kind":"fixture.log","instance":"log","destination":{"type":"new_section","section":"logs","index":0,
            "location":{"type":"dock","zone":"left"},"size":{"width":280,"height":240}}}}),
            json!({"command":"panel.collapse","params":{"target":{"type":"instance","id":"log"},"collapsed":true}}),
        ]
    }
    #[test]
    fn panel_control_single_atomic_batch_and_script_share_live_runtime_without_geometry_or_camera_work() {
        use solidcraft_engine::panels::ActionSink;
        let mut single = panel_command_app();
        let mut batch = panel_command_app();
        let mut script = panel_command_app();
        // A one-body design with a deliberately different camera exercises the
        // old first-body-fit condition, rather than making it vacuously false.
        for app in [&mut single, &mut batch, &mut script] {
            app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
            app.cam.distance *= 1.5;
            app.session.mark_saved();
        }
        let doc = single.session.doc.clone();
        let model = single.session.model.state();
        let camera = single.cam;
        let meshes: Vec<_> = model.bodies.iter().map(|body| body.cached_mesh()).collect();
        let invariant = (single.session.document_id.clone(), single.session.revision, single.session.undo.len(), single.session.is_dirty());
        for step in panel_steps() {
            assert_eq!(panel_control(&mut single, "engine.execute", step)["ok"], true);
        }
        assert_eq!(panel_control(&mut batch, "engine.batch", json!({"commands":panel_steps(),"param_check":"strict"}))["ok"], true);
        assert_eq!(panel_control(&mut script, "engine.script", json!({"commands":panel_steps(),"param_check":"strict"}))["ok"], true);
        let live = single.panel_runtime().unwrap().layout().inspect();
        assert_eq!(batch.panel_runtime().unwrap().layout().layout(), &live.layout);
        assert_eq!(script.panel_runtime().unwrap().layout().layout(), &live.layout);
        assert_eq!(panel_control(&mut single, "engine.execute", json!({"command":"layout.get"}))["result"]["state"]["revision"], live.revision);
        assert!(crate::agent_cursor::picks(&single, "panel.open", &panel_steps()[0]["params"]).is_empty());
        assert_eq!(single.cam, camera);
        assert_eq!((single.session.document_id.clone(), single.session.revision, single.session.undo.len(), single.session.is_dirty()), invariant);
        assert!(std::sync::Arc::ptr_eq(&doc, &single.session.doc));
        assert!(std::sync::Arc::ptr_eq(&model, &single.session.model.state()));
        for (old, new) in meshes.iter().zip(single.session.model.state().bodies.iter().map(|body| body.cached_mesh())) {
            match (old, new) {
                (Some(a), Some(b)) => assert!(std::sync::Arc::ptr_eq(a, &b)),
                (None, None) => {}
                _ => panic!("layout changed tessellation cache"),
            }
        }
    }
    #[test]
    fn panel_control_reports_structured_missing_capability_unknown_fields_and_lifecycle_batch_errors() {
        use solidcraft_engine::panels::ActionSink;
        let mut disabled = crate::SolveApp::new(solidcraft_engine::Session::default(), Default::default());
        let reply = panel_control(&mut disabled, "engine.execute", json!({"command":"layout.get"}));
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["panel_error"]["rule"], "capability");
        let mut app = panel_command_app();
        for check in ["off", "warn", "strict"] {
            let reply = panel_control(&mut app, "engine.execute", json!({"command":"panel.list","params":{"unknown":true},"param_check":check}));
            assert_eq!(reply["ok"], false);
            assert_eq!(reply["panel_error"]["rule"], "schema");
            assert_eq!(reply["param_check"], check);
        }
        assert_eq!(panel_control(&mut app, "engine.execute", panel_steps()[0].clone())["ok"], true);
        let before = app.panel_runtime().unwrap().layout().inspect();
        let reply = panel_control(
            &mut app,
            "engine.batch",
            json!({"commands":[
            {"command":"panel.close","params":{"target":{"type":"instance","id":"log"}}},
            {"command":"panel.open","params":{"kind":"fixture.log","instance":"log"}}]}),
        );
        assert_eq!(reply["ok"], false);
        assert_eq!(reply["panel_error"]["rule"], "lifecycle");
        assert_eq!(app.panel_runtime().unwrap().layout().inspect(), before);
        // Refused before its first step, nothing ran: `rolled_back` as a rollback that went back
        // reports it (#10749).
        let refused = json!([panel_steps()[1].clone(), {"command":"solid.boxx","params":{}}]);
        let reply = panel_control(&mut app, "engine.batch", json!({"commands":refused.clone()}));
        assert_eq!((&reply["result"]["completed"], &reply["result"]["rolled_back"]), (&json!(0), &json!(true)), "{reply}");
        let reply = panel_control(&mut app, "engine.batch", json!({"commands":refused,"rollback":false}));
        assert_eq!(reply["result"]["rolled_back"], false, "{reply}");
        assert_eq!(app.panel_runtime().unwrap().layout().inspect(), before);
    }
    #[test]
    fn panel_control_catalogue_batches_and_scripts_retain_memory_and_refuse_unsupported_atomic_domains() {
        let mut app = panel_command_app();
        assert_eq!(panel_control(&mut app, "engine.execute", panel_steps()[0].clone())["ok"], true);
        let reply = panel_control(
            &mut app,
            "engine.batch",
            json!({"commands":[
            {"command":"layout.save","params":{"name":"Control saved"}},
            {"command":"layout.reset"}, {"command":"layout.apply","params":{"name":"Control saved"}}, {"command":"layout.get"}]}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["completed"], 4);
        assert_eq!(reply["result"]["results"][3]["state"]["layout"]["instances"][0]["id"], "log");
        let mixed = json!({"commands":[{"command":"layout.get"},{"command":"file.new"}]});
        let before = app.session.document_id.clone();
        let reply = panel_control(&mut app, "engine.batch", mixed);
        assert_eq!(reply["panel_error"]["rule"], "capability");
        assert_eq!(app.session.document_id, before);
        let reply = panel_control(
            &mut app,
            "engine.script",
            json!({"commands":[
            {"command":"layout.workspace.select","params":{"workspace":"fixture.other"}},
            {"command":"layout.apply","params":{"name":"Control saved"}}, {"command":"layout.get"}]}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"][2]["state"]["layout"]["workspace"], "fixture.other");
    }

    #[test]
    fn null_panel_params_match_single_atomic_sequential_and_script_routes() {
        let mut app = panel_command_app();
        let expected = app.run("panel.list", json!({})).unwrap();
        assert_eq!(app.run("panel.list", serde_json::Value::Null).unwrap(), expected);
        let single = panel_control(&mut app, "engine.execute", json!({"command":"panel.list","params":null}));
        assert_eq!(single["result"], expected);
        for (method, rollback) in [("engine.batch", true), ("engine.batch", false), ("engine.script", false)] {
            let reply = panel_control(
                &mut app,
                method,
                json!({"rollback":rollback,"commands":[
                    {"command":"panel.list","params":null},{"command":"layout.get","params":null},
                ]}),
            );
            assert_eq!(reply["ok"], true, "{method}: {reply}");
            let results = if method == "engine.script" { &reply["result"] } else { &reply["result"]["results"] };
            assert_eq!(results[0], expected, "{method}");
            assert_eq!(results[1]["state"], expected["state"]);
        }
    }

    #[test]
    fn null_normal_document_params_remain_accepted_in_panel_containing_sequences() {
        for method in ["engine.batch", "engine.script"] {
            let mut app = panel_command_app();
            let previous = app.session.document_id.clone();
            let reply = panel_control(
                &mut app,
                method,
                json!({"rollback":false,"commands":[
                    {"command":"file.new","params":null},{"command":"panel.list","params":null},{"command":"parameters.list","params":null},
                ]}),
            );
            assert_eq!(reply["ok"], true, "{reply}");
            assert!(reply["result"].get("failed").is_none(), "{reply}");
            assert_ne!(app.session.document_id, previous);
            assert_eq!(app.panel_runtime().unwrap().environment().document.as_ref().unwrap().0, app.session.document_id);
        }
    }

    #[test]
    fn native_form_validation_sequences_refuse_before_any_step_runs() {
        for off_thread in [false, true] {
            for method in ["engine.batch", "engine.script"] {
                let mut h = crate::scenario::Harness::new();
                h.app.apply_off_thread = Some(std::time::Duration::ZERO);
                h.app.preferences.agent_off_thread = off_thread;
                let document = h.app.session.doc.to_json();
                let uid = h.app.session.uid;
                let commands = json!([
                    {"command":"file.new","params":{}},
                    {"id":"FORM.PROTOTYPE.VALIDATE","params":{}}
                ]);
                let reply = h.call(method, json!({"commands":commands,"rollback":false}));
                assert_eq!(reply["ok"], false, "{reply}");
                assert!(reply["error"].as_str().unwrap().contains("separate engine.execute"), "{reply}");
                assert_eq!(h.app.session.uid, uid);
                assert_eq!(h.app.session.doc.to_json(), document);
                if method == "engine.script" {
                    let reply = h.call(method, commands);
                    assert_eq!(reply["ok"], false, "{reply}");
                    assert_eq!(h.app.session.uid, uid);
                }
            }
        }
    }
    #[test]
    fn blur_control_validates_before_mutation_and_reports_no_gpu() {
        let mut h = crate::scenario::Harness::new();
        for invalid in [json!(-1), json!(61), json!("18"), json!(null)] {
            let reply = h.call("ui.blur", json!({"radius_px":invalid}));
            assert_eq!(reply["ok"], false, "{reply}");
            assert_eq!(h.app.blur.radius(), 0.0);
        }
        let reply = h.call("ui.blur", json!({"radius_px":18,"surface_alpha":2}));
        assert_eq!(reply["ok"], false);
        assert_eq!(h.app.blur.radius(), 0.0);
        let reply = h.call("ui.blur", json!({"radius_px":18,"surface_alpha":0.7}));
        assert_eq!(reply["ok"], true);
        assert!(matches!(h.app.blur.capability(), crate::blur::Capability::Unavailable(_)));
        h.frames(2);
        assert_eq!(h.app.blur.counters().textures_created, 0);
        assert_eq!(h.app.blur.counters().markers_emitted, 0);
        h.call("ui.blur", json!({"radius_px":0,"surface_alpha":null}));
        assert_eq!(h.app.blur.radius(), 0.0);
    }

    #[test]
    fn blur_evidence_fixtures_are_atomic_transient_and_never_fake_support() {
        let mut h = crate::scenario::Harness::new();
        let source: Value = serde_json::from_str(include_str!("../tests/fixtures/theme-blur.json")).unwrap();
        assert_eq!(h.call("ui.prefs", json!({"theme_import":source,"theme_options":{"blur-review":{"blur":40}}}))["ok"], true);
        h.frames(2);
        let saved = h.app.preferences.theme_options.clone();
        let revision = h.app.session.revision;
        for invalid in [json!(null), json!([]), json!("available"), json!("unknown")] {
            assert_eq!(h.call("ui.blur", json!({"fixture":invalid,"radius_px":8}))["ok"], false);
            assert_eq!(h.app.blur.radius(), 40.0);
            assert_eq!(h.app.blur_session.harness_radius, None);
        }
        for fixture in ["gpu-software", "reduce-transparency", "web-unsupported"] {
            let reply = h.call("ui.blur", json!({"fixture":fixture}));
            assert_eq!(reply["result"]["evidence_fixture"], fixture);
            assert_eq!(reply["result"]["available"], false);
            h.frames(2);
            assert_eq!(h.app.blur.counters().textures_created, 0);
            assert_eq!(h.app.blur.counters().markers_emitted, 0);
            assert_eq!(h.app.preferences.theme_options, saved);
        }
        h.call("ui.blur", json!({"fixture":"clear"}));
        h.call("ui.blur", json!({"fixture":"guard-60"}));
        assert_eq!((h.app.blur_session.guard.cap, h.app.blur_session.guard.notice), (4, true));
        assert_eq!(h.app.blur_session.evidence_fixture, Some("guard-60"));
        h.app.blur_session.guard.undo();
        assert_eq!((h.app.blur_session.guard.cap, h.app.blur_session.guard.opted_out), (5, true));
        h.call("ui.blur", json!({"fixture":"guard-60"}));
        assert_eq!(h.app.blur_session.guard.cap, 5);
        assert_eq!(h.app.session.revision, revision, "quality actions never enter document undo");
        assert_eq!(h.app.preferences.theme_options, saved);
        h.call("ui.blur", json!({"fixture":"clear"}));
        assert!(h.app.blur_session.evidence_fixture.is_none());
        assert!(matches!(h.app.blur.capability(), crate::blur::Capability::Unavailable(_)), "clearing a fixture cannot manufacture a GPU");
    }

    use serde_json::json;
    use solidcraft_engine::panels::ActionSink;
    use solidcraft_engine::{Sel, Session};

    use super::*;
    use crate::Services;

    #[test]
    fn contextual_command_metadata_matches_live_focus_without_side_effects() {
        fn metadata(app: &mut SolveApp, reason_key: Option<&str>) {
            let enabled = reason_key.is_none();
            let document = app.session.doc.clone();
            let model = app.session.model.state();
            let revision = app.session.revision;
            let evaluations = app.session.evaluation_count();
            let undo = app.session.undo.len();
            let before = crate::panel_runtime::inspect_host_specimen(app).unwrap();
            let command = solidcraft_engine_app::find_command("panel.focus.next").unwrap();
            let interactive = crate::render_workspace::interactive_command_info(app, command);
            let commands = execute(app, "engine.commands", json!({})).unwrap();
            let row = commands.as_array().unwrap().iter().find(|row| row["id"] == "panel.focus.next").unwrap();
            assert_eq!(interactive.enabled, enabled);
            assert_eq!(row["enabled"], enabled);
            assert_eq!(row["disabled_reason"], json!(interactive.disabled_reason));
            assert_eq!(row["disabled_reason"], json!(reason_key.map(|key| app.tr_by_id(key))), "each context reports its exact localized refusal");
            assert_eq!(crate::panel_runtime::inspect_host_specimen(app).unwrap(), before);
            assert!(std::sync::Arc::ptr_eq(&document, &app.session.doc));
            assert!(std::sync::Arc::ptr_eq(&model, &app.session.model.state()));
            assert_eq!(app.session.revision, revision);
            assert_eq!(app.session.evaluation_count(), evaluations);
            assert_eq!(app.session.undo.len(), undo);
        }
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        metadata(&mut h.app, Some("ui.panel_host.rule.availability"));
        crate::panel_runtime::control_specimen(&mut h.app, &json!({"preset":"docks"})).unwrap();
        metadata(&mut h.app, Some("ui.panel_host.rule.availability")); // Host exists, but has no presented frame.
        h.frames(4);
        let header = h
            .app
            .universal_panel_frame()
            .unwrap()
            .controls
            .iter()
            .find(|control| {
                control.enabled
                    && matches!(
                        control.target,
                        crate::panel_runtime::HostControlTarget::Pointer(crate::panel_runtime::HostPointerTarget::Header { .. })
                    )
            })
            .unwrap()
            .clone();
        h.ctx.memory_mut(|memory| memory.request_focus(header.id));
        metadata(&mut h.app, None);
        h.ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique("foreign-contextual-focus")));
        metadata(&mut h.app, Some("ui.panel_host.rule.availability"));
        h.ctx.memory_mut(|memory| memory.request_focus(header.id));
        let old_document_id = h.app.session.document_id.clone();
        h.app.session.document_id = "metadata-incoming-document".into();
        metadata(&mut h.app, Some("ui.panel_host.rule.availability"));
        h.app.session.document_id = old_document_id;
        metadata(&mut h.app, None);
        let section = h.app.universal_panel_frame().unwrap().layout.sections[0].section.clone();
        let stale_revision = h.app.universal_panel_frame().unwrap().layout.revision;
        h.app
            .dispatch_panel_layout(solidcraft_engine::panels::LayoutAction::Apply {
                expected_revision: Some(stale_revision),
                mutations: vec![solidcraft_engine::panels::Mutation::Collapse { section, collapsed: true }],
            })
            .unwrap();
        assert_ne!(h.app.panel_runtime().unwrap().layout().inspect().revision, stale_revision);
        metadata(&mut h.app, Some("ui.panel_host.rule.revision"));
    }

    #[test]
    fn panel_fixture_validates_whole_request_before_activation() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let doc = app.session.doc.clone();
        let model = app.session.model.state();
        let camera = app.cam;
        for params in [
            Value::Null,
            json!([]),
            json!({"enabled":null}),
            json!({"enabled":"true"}),
            json!({"preset":false}),
            json!({"preset":"unknown"}),
            json!({"preset":"x".repeat(4096)}),
            json!({"enabled":false,"preset":"docks"}),
            json!({"enabled":true,"unknown":0}),
            json!({"preset":"surfaces","translucency_percent":-1}),
            json!({"preset":"surfaces","translucency_percent":101}),
            json!({"preset":"surfaces","translucency_percent":"50"}),
            json!({"preset":"surfaces","translucency_percent":null}),
            json!({"translucency_percent":50}),
            json!({"reduced_motion":true}),
            json!({"preset":"docks","reduced_motion":null}),
            json!({"enabled":false,"reduced_motion":true}),
            json!({"enabled":false,"translucency_percent":50}),
        ] {
            assert!(crate::panel_runtime::control_specimen(&mut app, &params).is_err(), "{params}");
            assert!(app.panel_runtime().is_none());
            assert!(!app.universal_panel_host_enabled());
            assert!(std::sync::Arc::ptr_eq(&doc, &app.session.doc));
            assert!(std::sync::Arc::ptr_eq(&model, &app.session.model.state()));
            assert_eq!(app.cam, camera);
        }
        let reply = crate::panel_runtime::control_specimen(&mut app, &json!({})).unwrap();
        assert_eq!(reply["enabled"], false);
        assert!(reply["host"].is_null());
    }

    #[test]
    fn panel_fixture_presets_mount_retained_content_and_inspection_does_not_tick() {
        let mut h = crate::scenario::Harness::new();
        for (name, count) in [
            ("docks", 4),
            ("tabs", 4),
            ("collapsed", 4),
            ("floating", 4),
            ("overflow", 24),
            ("pinned", 4),
            ("columns", 3),
            ("stack_tabs", 4),
            ("content_fill", 2),
            ("inline", 1),
            ("surfaces", 6),
        ] {
            let before = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap()["session"].clone();
            h.step(&json!({"panel_fixture":{"enabled":true,"preset":name}})).unwrap();
            h.frames(2);
            assert!(h.app.universal_panel_host_enabled());
            assert!(h.app.universal_panel_frame().is_some());
            let first = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
            let second = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
            assert_eq!(first, second, "inspection itself must not tick or dispatch");
            assert_eq!(first["runtime"]["probe"]["preset"], name);
            assert_eq!(first["runtime"]["controller_count"], count);
            assert_eq!(first["session"], before, "host-only work changed Session for {name}");
            assert_eq!(first["runtime"]["probe"]["content_command_calls"], 0);
            let takeover = crate::panel_runtime::control_specimen(&mut h.app, &json!({"enabled":true,"preset":"tabs"}));
            assert!(takeover.is_err());
            assert_eq!(crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap(), second);
            h.step(&json!({"panel_fixture":{"enabled":false}})).unwrap();
            assert!(h.app.panel_runtime().is_some());
            assert!(h.app.universal_panel_host_enabled());
        }
    }

    #[test]
    fn panel_surface_fixture_converts_translucency_without_saving_preferences() {
        for percent in [0, 50, 100] {
            let mut h = crate::scenario::Harness::new();
            let preferences = serde_json::to_value(&h.app.preferences).unwrap();
            crate::panel_runtime::control_specimen(&mut h.app, &json!({"preset":"surfaces","translucency_percent":percent})).unwrap();
            h.frames(4);
            let reply = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
            let sections = reply["host"]["sections"].as_array().unwrap();
            assert!(!sections.is_empty());
            for section in sections {
                let alpha = section["paint_alpha"].as_u64().unwrap();
                assert!(
                    alpha >= ((100 - percent) as f64 * 255.0 / 100.0).ceil() as u64,
                    "readability protection can only increase the requested opacity: {section}"
                );
                assert!(!section["contrast"].is_null(), "every painted surface reports its contrast decision");
            }
            assert_eq!(serde_json::to_value(&h.app.preferences).unwrap(), preferences);
        }
    }

    #[test]
    fn panel_fixture_live_opacity_updates_retain_controllers_layout_and_document() {
        let mut h = crate::scenario::Harness::new();
        crate::panel_runtime::control_specimen(&mut h.app, &json!({"preset":"surfaces","translucency_percent":0})).unwrap();
        h.frames(4);
        let document = h.app.session.doc.clone();
        let model = h.app.session.model.state();
        let camera = h.app.cam;
        let preferences = serde_json::to_value(&h.app.preferences).unwrap();
        let before = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
        let sections = h
            .app
            .universal_panel_frame()
            .unwrap()
            .layout
            .sections
            .iter()
            .map(|section| (section.section.clone(), section.outer, section.body, section.surface))
            .collect::<Vec<_>>();
        for percent in [50, 100, 0] {
            let prior = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
            let updated = crate::panel_runtime::control_specimen(&mut h.app, &json!({"translucency_percent":percent})).unwrap();
            assert_eq!(updated["runtime"], prior["runtime"], "updating opacity does not tick, dispatch or replace content");
            h.frames(4);
            let after = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
            assert_eq!(after["runtime"]["layout"], before["runtime"]["layout"]);
            for (old, new) in
                before["runtime"]["probe"]["controllers"].as_array().unwrap().iter().zip(after["runtime"]["probe"]["controllers"].as_array().unwrap())
            {
                assert_eq!(new["controller_identity"], old["controller_identity"]);
                assert_eq!(new["draft"], old["draft"]);
                assert_eq!(new["transaction_live"], old["transaction_live"]);
            }
            assert_eq!(
                h.app
                    .universal_panel_frame()
                    .unwrap()
                    .layout
                    .sections
                    .iter()
                    .map(|section| (section.section.clone(), section.outer, section.body, section.surface))
                    .collect::<Vec<_>>(),
                sections
            );
            assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
            assert!(std::sync::Arc::ptr_eq(&model, &h.app.session.model.state()));
            assert_eq!(h.app.cam, camera);
            assert_eq!(serde_json::to_value(&h.app.preferences).unwrap(), preferences);
            if percent == 0 {
                assert!(h.app.universal_panel_frame().unwrap().layout.sections.iter().all(|section| section.paint_alpha == Some(255)));
            }
        }
        h.app.disable_universal_panel_host().unwrap();
        assert!(crate::panel_runtime::control_specimen(&mut h.app, &json!({"translucency_percent":50})).is_err());
    }

    #[test]
    fn panel_fixture_language_and_motion_refresh_preserve_layout_controllers_and_session() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.language = "en".into();
        crate::panel_runtime::control_specimen(&mut h.app, &json!({"preset":"surfaces"})).unwrap();
        h.frames(4);
        let runtime = h.app.panel_runtime().unwrap();
        let instance = runtime.layout().layout().instances.iter().find(|instance| instance.kind.0 == "fixture.editor").unwrap().id.clone();
        h.app.run("panel.focus", json!({"target":{"type":"instance","id":instance}})).unwrap();
        h.frames(4);
        let owner = h.app.panel_runtime().unwrap().instance_owner(&instance).unwrap();
        let draft_id = egui::Id::unique(("specimen-draft", &instance, &owner));
        h.ctx.memory_mut(|memory| memory.request_focus(draft_id));
        h.frame_with(vec![egui::Event::Text("retained locale selection".into())]);
        let mut state = egui::TextEdit::load_state(&h.ctx, draft_id).unwrap();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(1), egui::text::CCursor::new(4))));
        state.store(&h.ctx, draft_id);
        h.frames(1);
        let selection = egui::TextEdit::load_state(&h.ctx, draft_id).unwrap().cursor.char_range();
        assert!(!selection.unwrap().is_empty(), "exercise an actual nonempty draft selection");
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(draft_id));
        let before = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
        let document = h.app.session.doc.clone();
        let model = h.app.session.model.state();
        let camera = h.app.cam;
        for (language, expected) in [("ar", "rtl"), ("he", "rtl"), ("en", "ltr")] {
            h.app.preferences.language = language.into();
            h.frames(4);
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(draft_id), "locale changes retain the actual focused draft");
            assert_eq!(egui::TextEdit::load_state(&h.ctx, draft_id).unwrap().cursor.char_range(), selection);
            let after = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
            assert_eq!(after["host"]["direction"], expected);
            assert_eq!(after["runtime"]["layout"], before["runtime"]["layout"]);
            for (old, new) in
                before["runtime"]["probe"]["controllers"].as_array().unwrap().iter().zip(after["runtime"]["probe"]["controllers"].as_array().unwrap())
            {
                assert_eq!(new["controller_identity"], old["controller_identity"]);
                assert_eq!(new["draft"], old["draft"]);
                assert_eq!(new["transaction_live"], old["transaction_live"]);
            }
            assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
            assert!(std::sync::Arc::ptr_eq(&model, &h.app.session.model.state()));
            assert_eq!(h.app.cam, camera);
        }
        for reduced in [true, false] {
            let updated = crate::panel_runtime::control_specimen(&mut h.app, &json!({"reduced_motion":reduced})).unwrap();
            assert_eq!(updated["runtime"]["reduced_motion"], reduced);
            assert_eq!(updated["runtime"]["layout"], before["runtime"]["layout"]);
            h.frames(4);
            assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(draft_id), "motion updates retain the actual focused draft");
            assert_eq!(egui::TextEdit::load_state(&h.ctx, draft_id).unwrap().cursor.char_range(), selection);
        }
    }

    #[test]
    fn panel_fixture_teardown_honors_live_editor_guard_atomically() {
        fn click_visible_guard(h: &mut crate::scenario::Harness, guard: &str) {
            for _ in 0..16 {
                let body =
                    h.app.universal_panel_frame().unwrap().layout.sections.iter().find(|section| section.instance.0 == "specimen-0").unwrap().body;
                let body = crate::panel_runtime::egui_rect(body.expect("expanded specimen body"));
                let checkbox = h
                    .output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|(_, node)| node.role() == egui::accesskit::Role::CheckBox && node.label() == Some(guard))
                    .and_then(|(_, node)| node.bounds())
                    .map(|bounds| {
                        egui::Rect::from_min_max(egui::pos2(bounds.x0 as f32, bounds.y0 as f32), egui::pos2(bounds.x1 as f32, bounds.y1 as f32))
                    });
                if let Some(checkbox) = checkbox.filter(|bounds| body.contains(bounds.center())) {
                    assert!(checkbox.intersect(body).is_positive(), "the real checkbox must be visible inside its actual Body clip");
                    let at = checkbox.center();
                    h.frame_with(vec![egui::Event::PointerMoved(at)]);
                    for pressed in [true, false] {
                        h.frame_with(vec![
                            egui::Event::PointerMoved(at),
                            egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE },
                        ]);
                    }
                    return;
                }
                // The specimen owns this ScrollArea. Accessibility also lists
                // clipped content, so reveal the real checkbox before clicking.
                let at = egui::pos2(body.center().x, body.top() + 4.0);
                h.frame_with(vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::MouseWheel {
                        source: egui::MouseWheelSource::Unknown,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -120.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                    },
                ]);
                for _ in 0..120 {
                    if !h.ctx.input(|input| input.is_scrolling()) {
                        break;
                    }
                    h.frame();
                }
                assert!(!h.ctx.input(|input| input.is_scrolling()), "the checkbox click requires a settled Body scroll");
            }
            panic!("the actual specimen guard checkbox was never revealed in its Body");
        }
        let mut h = crate::scenario::Harness::new();
        h.step(&json!({"panel_fixture":{"preset":"docks"}})).unwrap();
        let guard = tr!(h.app, "ui.panel_fixture.guard").to_string();
        click_visible_guard(&mut h, &guard);
        let before = crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap();
        let editor = &before["runtime"]["probe"]["controllers"][0];
        assert_eq!(editor["reject_cancel"], true);
        assert_eq!(editor["transaction_live"], true);
        assert!(crate::panel_runtime::control_specimen(&mut h.app, &json!({"enabled":false})).is_err());
        assert_eq!(crate::panel_runtime::inspect_host_specimen(&mut h.app).unwrap(), before);
        click_visible_guard(&mut h, &guard);
        h.step(&json!({"panel_fixture":{"enabled":false}})).unwrap();
        let layout = h.app.panel_runtime().unwrap().layout().layout();
        let browser = solidcraft_engine::panels::InstanceId::new("browser").unwrap();
        assert!(layout.instance(&browser).is_ok(), "the workspace restores production panels after teardown");
    }

    #[test]
    fn panel_fixture_rejects_takeover_and_teardown_of_unrelated_runtime() {
        let harness = crate::panel_runtime::PanelMountHarness::new(false).unwrap();
        #[derive(Default)]
        struct Provider {
            models: crate::panel_runtime::FakeModels,
            commands: crate::panel_runtime::FakeContentCommands,
            local: crate::panel_runtime::FakeLocalServices,
        }
        impl crate::panel_runtime::AppPanelServices for Provider {
            fn refresh_read_only(&mut self, _: &Session) -> solidcraft_engine::panels::PanelResult<()> {
                Ok(())
            }
            fn services(&mut self) -> crate::panel_runtime::ContentServices<'_> {
                crate::panel_runtime::ContentServices { models: &self.models, commands: &mut self.commands, local: &mut self.local }
            }
        }
        let mut app = SolveApp::new(Session::default(), Services::default());
        app.panel_runtime = Some(crate::panel_runtime::AppPanelRuntime::new(harness.runtime, Box::<Provider>::default()).unwrap());
        let before = app.panel_runtime().unwrap().layout().inspect();
        for params in [json!({"enabled":true}), json!({"enabled":false})] {
            assert!(crate::panel_runtime::control_specimen(&mut app, &params).is_err());
            assert_eq!(app.panel_runtime().unwrap().layout().inspect(), before);
        }
    }

    #[test]
    fn viewport_status_fixture_rejects_hostile_presets_without_mutating_the_session() {
        let mut h = crate::scenario::Harness::new();
        let revision = h.app.session.revision;
        for params in [Value::Null, json!([]), json!({}), json!({"preset":false}), json!({"preset":[]}), json!({"preset":"unknown"})] {
            let reply = h.call("ui.status_fixture", params);
            assert_eq!(reply["ok"], false, "{reply}");
            assert_eq!(h.app.session.revision, revision);
        }
        let reply = h.call("ui.status_fixture", json!({"preset":"mode"}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(h.app.session.revision, revision);
        assert!(h.app.session.analysis.is_none());
        for preset in ["off", "mode"] {
            h.call("ui.status_fixture", json!({"preset":preset}));
            h.call("ui.resize", json!({"width":200,"height":600}));
            h.frames(4);
            assert_eq!(h.app.session.revision, revision);
            h.call("ui.resize", json!({"width":1400,"height":900}));
            h.frames(4);
        }
    }

    #[test]
    fn touchpad_automation_moves_with_modifiers_and_releases_without_buttons() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.nav = "touchpad".into();
        h.call("ui.move", json!({"x":800,"y":500}));
        let before = h.app.cam;
        h.call("ui.move", json!({"x":800,"y":500,"shift":true}));
        h.step(&json!({"move":[830,520],"shift":true})).unwrap();
        assert_ne!(h.app.cam.target, before.target);
        assert_eq!(h.app.cam.yaw, before.yaw);
        assert!(!h.ctx.input(|i| i.pointer.any_down()));
        h.call("ui.move", json!({"x":830,"y":520,"alt":true}));
        h.step(&json!({"move":[850,530],"alt":true})).unwrap();
        assert!((h.app.cam.yaw - before.yaw - 0.16).abs() < 1e-6);
        let after = h.app.cam;
        h.call("ui.move", json!({"x":800,"y":500}));
        h.frames(3);
        assert_eq!(h.app.cam, after);
        assert!(h.ctx.input(|i| i.modifiers.is_none()));
        assert!(!h.app.session.has_selection());
        assert!(h.app.viewport.boxsel.is_none());
    }

    /// #8480: `ui.scroll` with `ctrl: true` replays a Ctrl+wheel pinch in points. Without
    /// `ctrl` the wheel stays a line wheel on the mouse path.
    #[test]
    fn scroll_sends_a_native_pinch_with_ctrl() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let ctx = crate::fonts::test_context();
        let (req, _) = ControlRequest::new("ui.scroll", json!({"x":200,"y":300,"delta":40,"ctrl":true}));
        assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(_)));
        // The pointer event is delivered a frame before the wheel (one pointer event per frame).
        let mut events = Vec::new();
        for _ in 0..3 {
            let mut raw = egui::RawInput::default();
            app.raw_input_hook(&mut raw);
            events.extend(raw.events);
        }
        let wheels: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { unit, delta, modifiers, .. } => Some((*unit, *delta, *modifiers)),
                _ => None,
            })
            .collect();
        assert_eq!(wheels.len(), 1, "one wheel event: {wheels:?}");
        let (unit, delta, modifiers) = wheels[0];
        assert_eq!(unit, egui::MouseWheelUnit::Point, "the pinch replay uses points");
        assert!((delta.y - 40.0).abs() < 1e-6, "points pass through: {delta:?}");
        assert!(modifiers.matches_any(egui::Modifiers::COMMAND), "Ctrl is held: {modifiers:?}");
        let changes: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                egui::Event::ModifiersChanged(m) => Some(*m),
                _ => None,
            })
            .collect();
        assert!(changes.iter().any(|m| m.matches_any(egui::Modifiers::COMMAND)), "Ctrl is set for the wheel: {changes:?}");
        assert_eq!(changes.last().copied(), Some(egui::Modifiers::NONE), "Ctrl is released after it: {changes:?}");
        app.synthetic.clear();

        let (req, _) = ControlRequest::new("ui.scroll", json!({"x":200,"y":300,"delta":40}));
        assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(_)));
        let mut events = Vec::new();
        for _ in 0..2 {
            let mut raw = egui::RawInput::default();
            app.raw_input_hook(&mut raw);
            events.extend(raw.events);
        }
        let wheel = events.iter().find_map(|e| match e {
            egui::Event::MouseWheel { unit, delta, modifiers, .. } => Some((*unit, *delta, *modifiers)),
            _ => None,
        });
        let (unit, delta, modifiers) = wheel.expect("a wheel event");
        assert_eq!(unit, egui::MouseWheelUnit::Line, "without ctrl the wheel stays a mouse wheel");
        assert!((delta.y * ctx.options(|o| o.input_options.line_scroll_speed) - 40.0).abs() < 1e-3, "lines land on the same points: {delta:?}");
        assert!(!modifiers.matches_any(egui::Modifiers::COMMAND), "no modifier without ctrl");
        assert!(app.synthetic.is_empty());
    }

    #[test]
    fn canvas_trace_control_scroll_can_hold_alt_for_a_continuous_gesture() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let ctx = crate::fonts::test_context();
        for hold in [false, true] {
            let (request, _) = ControlRequest::new("ui.scroll", json!({"x":200,"y":300,"delta":40,"alt":true,"hold_modifiers":hold}));
            assert!(matches!(handle(&mut app, &ctx, &request), Outcome::Done(_)));
            let mut events = Vec::new();
            for _ in 0..4 {
                let mut raw = egui::RawInput::default();
                app.raw_input_hook(&mut raw);
                events.extend(raw.events);
            }
            assert_eq!(
                events.iter().filter(|e| matches!(e, egui::Event::MouseWheel { modifiers, .. } if modifiers.alt && !modifiers.ctrl)).count(),
                1
            );
            let changes: Vec<_> = events.iter().filter_map(|e| if let egui::Event::ModifiersChanged(m) = e { Some(*m) } else { None }).collect();
            assert_eq!(changes.last().copied(), Some(if hold { egui::Modifiers::ALT } else { egui::Modifiers::NONE }));
            assert!(app.synthetic.is_empty());
        }
    }

    #[test]
    fn scroll_rejects_invalid_input_without_queuing_events() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let ctx = crate::fonts::test_context();
        for invalid in
            [json!({"unit":"invalid"}), json!({"unit":42}), json!({"unit":null}), json!({"x":1e300}), json!({"y":-1e300}), json!({"delta":1e300})]
        {
            let mut params = json!({"x":200,"y":300,"delta":40,"ctrl":true});
            params.as_object_mut().unwrap().extend(invalid.as_object().unwrap().clone());
            let (req, _) = ControlRequest::new("ui.scroll", params.clone());
            let Outcome::Done(reply) = handle(&mut app, &ctx, &req) else { panic!("not a scroll reply") };
            assert_eq!(reply["ok"], false, "{params}: {reply}");
            assert!(app.synthetic.is_empty(), "a rejected scroll must not queue input: {params}");
        }
    }

    #[test]
    fn touchpad_drag_positioning_releases_previous_motion_modifiers() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.navigation.nav = "touchpad".into();
        h.call("ui.move", json!({"x":800,"y":500}));
        for modifier in ["shift", "alt"] {
            let mut params = json!({"x":800,"y":500});
            params[modifier] = json!(true);
            h.call("ui.move", params);
            let before = h.app.cam;
            h.call("ui.drag", json!({"x0":900,"y0":500,"x1":930,"y1":520,"shift":true,"steps":2}));
            assert_eq!(h.app.cam, before, "positioning a selection drag must not inherit {modifier} motion");
            assert!(!h.ctx.input(|i| i.pointer.any_down()));
        }
    }

    /// A `ui.drag` keeps its keys until its last button comes up: a tapped chord button
    /// (`chord_tap`) letting go first doesn't turn a Shift+middle orbit into a pan (#14589).
    #[test]
    fn a_drag_keeps_its_keys_after_its_tapped_chord_button_comes_up() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20})).unwrap();
        h.settle();
        h.app.preferences.navigation.choose_preset(crate::prefs::nav_preset("fusion"));
        h.app.preferences.navigation.nav_drag_keeps_mode = false;
        let before = h.app.cam;
        h.call("ui.drag", json!({"x0":640,"y0":400,"x1":760,"y1":400,"button":"middle","shift":true,"chord_tap":"right","steps":10}));
        h.frames(5);
        let after = h.app.cam;
        assert!((after.yaw - before.yaw).abs() > 1e-4, "Shift+middle still orbits after the tap: {before:?} -> {after:?}");
        assert!(!h.ctx.input(|i| i.pointer.any_down()));
    }

    #[test]
    fn touchpad_text_prefix_does_not_collapse_queued_pointer_frames() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let ctx = crate::fonts::test_context();
        let (req, _) = ControlRequest::new("ui.text", json!({"text":"prefix"}));
        assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(_)));
        for params in [json!({"x":10,"y":10,"shift":true}), json!({"x":20,"y":20,"alt":true}), json!({"x":30,"y":30})] {
            let (req, _) = ControlRequest::new("ui.move", params);
            assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(_)));
        }
        for (p, shift, alt) in [(10.0, true, false), (20.0, false, true), (30.0, false, false)] {
            let mut raw = egui::RawInput::default();
            app.raw_input_hook(&mut raw);
            let mut out = ctx.run_ui(raw, |ui| {
                ui.input(|i| {
                    assert_eq!(i.pointer.hover_pos(), Some(egui::pos2(p, p)));
                    assert_eq!((i.modifiers.shift, i.modifiers.alt), (shift, alt));
                });
            });
            out.textures_delta.clear();
        }
        assert!(app.synthetic.is_empty());
    }

    #[test]
    fn touchpad_automation_preserves_each_queued_moves_modifiers() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let ctx = crate::fonts::test_context();
        for params in [json!({"x":10,"y":10,"shift":true}), json!({"x":20,"y":20,"alt":true}), json!({"x":30,"y":30})] {
            let (req, _) = ControlRequest::new("ui.move", params);
            assert!(matches!(handle(&mut app, &ctx, &req), Outcome::Done(_)));
        }
        for (p, shift, alt) in [(10.0, true, false), (20.0, false, true), (30.0, false, false)] {
            let mut raw = egui::RawInput::default();
            app.raw_input_hook(&mut raw);
            let mut out = ctx.run_ui(raw, |ui| {
                ui.input(|i| {
                    assert_eq!(i.pointer.hover_pos(), Some(egui::pos2(p, p)));
                    assert_eq!((i.modifiers.shift, i.modifiers.alt), (shift, alt));
                    assert!(!i.pointer.any_down());
                });
            });
            out.textures_delta.clear();
        }
        assert!(app.synthetic.is_empty());
    }

    /// The control bridge closes clean designs only, without discarding unsaved work (#18781).
    #[test]
    fn document_close_refuses_dirty_or_switched_tabs_and_keeps_other_designs() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let empty = h.call("document.close", json!({}));
        assert_eq!(empty["ok"], false, "{empty}");
        assert_eq!(h.app.docs.count(), 1);

        h.app.run("solid.box", json!({"length":10,"width":10,"height":10})).unwrap();
        let first = h.app.session.document_id.clone();
        let old = h.app.session.doc.to_json();
        for bad in [json!({"document_id":"different"}), json!({"force":true}), json!({"document_id":7}), json!([])] {
            let reply = h.call("document.close", bad);
            assert_eq!(reply["ok"], false, "{reply}");
            assert_eq!(h.app.session.document_id, first);
            assert_eq!(h.app.session.doc.to_json(), old);
        }
        let reply = h.call("document.close", json!({"document_id":first}));
        assert_eq!(reply["ok"], false, "unsaved design is preserved: {reply}");
        assert!(reply["error"].as_str().unwrap().contains("unsaved"));
        assert!(h.app.docs.closing.is_none(), "no interactive prompt blocks an agent");
        assert_eq!(h.app.session.doc.to_json(), old);

        let path = h.dir.join("close-safe.solidcraft");
        h.app.run("file.save_as", json!({"path": path.to_string_lossy()})).unwrap();
        assert!(!h.app.session.is_dirty());
        let reply = h.call("document.close", json!({"document_id":first}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["closed_document_id"], first);
        assert_ne!(reply["result"]["document_id"], first);
        assert_eq!(reply["result"]["documents"], 1);
        assert!(crate::documents::active_is_blank(&h.app));
        assert!(h.app.docs.closing.is_none());
        assert!(path.exists(), "closing never deletes the saved file");

        h.app.run("solid.box", json!({"length":3,"width":4,"height":5,"body_name":"Keep"})).unwrap();
        h.app.run("file.save_as", json!({"path": h.dir.join("keep.solidcraft").to_string_lossy()})).unwrap();
        let kept = h.app.session.document_id.clone();
        let unchanged = h.app.session.doc.to_json();
        let new = h.call("ui.documents", json!({"action":"new"}));
        assert_eq!(new["result"]["documents"].as_array().unwrap().len(), 2);
        assert_ne!(h.app.session.document_id, kept);
        let closed = h.call("document.close", json!({}));
        assert_eq!(closed["ok"], true, "{closed}");
        assert_eq!(closed["result"]["document_id"], kept);
        assert_eq!(h.app.session.doc.to_json(), unchanged, "the other tab is unchanged");
        assert_eq!(h.app.docs.count(), 1);
        assert!(crate::control_job::changes_the_design("document.close"), "it must wait for computation");
    }

    /// The control bridge closes the shown design with unsaved changes only when told
    /// `discard: true`, an edited read-only one included, and asks nothing: no save prompt opens,
    /// and the design shown next keeps what it holds. Without it, or with `discard: false`, the
    /// design stays open as it was.
    #[test]
    fn document_close_discard_closes_a_dirty_design_without_a_prompt() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4})).unwrap();
        h.app.run("file.save_as", json!({"path": h.dir.join("kept.solidcraft").to_string_lossy()})).unwrap();
        let kept = h.app.session.document_id.clone();

        h.call("ui.documents", json!({"action": "new"}));
        assert_eq!(h.app.docs.count(), 2);
        h.app.run("solid.box", json!({"length": 6, "width": 6, "height": 6})).unwrap();
        h.app.session.read_only = true;
        let edited = h.app.session.document_id.clone();
        let old = h.app.session.doc.to_json();
        for refused in [json!({"document_id": edited}), json!({"document_id": edited, "discard": false})] {
            let reply = h.call("document.close", refused.clone());
            assert_eq!(reply["ok"], false, "{refused}: {reply}");
            assert!(reply["error"].as_str().unwrap().contains("file.save_as"), "{refused}: {reply}");
            assert_eq!(h.app.session.document_id, edited);
            assert_eq!(h.app.session.doc.to_json(), old);
            assert!(h.app.docs.closing.is_none(), "no interactive prompt blocks an agent");
        }

        let reply = h.call("document.close", json!({"document_id": edited, "discard": true}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["result"]["closed_document_id"], json!(edited), "{reply}");
        assert_eq!(reply["result"]["document_id"], json!(kept), "{reply}");
        assert_eq!(h.app.docs.count(), 1);
        assert_eq!(h.app.session.document_id, kept);
        assert!(!h.app.session.is_dirty(), "the saved design is untouched");
        assert!(h.app.docs.closing.is_none() && h.app.docs.closing_busy.is_none());
    }

    /// #6646: `document.revision` names the active design and what it holds. The revision moves on
    /// an edit, a parameter, a hide, an undo and a redo, never on a read or a selection, and never
    /// comes back; the id stays through edits and is another for another tab of the same name.
    #[test]
    fn document_revision_follows_the_design_and_tells_tabs_apart() {
        fn now(h: &mut crate::scenario::Harness) -> (String, u64) {
            let r = h.call("document.revision", json!({}));
            assert_eq!(r["ok"], true, "{r}");
            (r["result"]["document_id"].as_str().unwrap_or_default().to_string(), r["result"]["revision"].as_u64().unwrap_or_default())
        }
        fn run(h: &mut crate::scenario::Harness, command: &str, params: Value) {
            let r = h.call("engine.execute", json!({"command": command, "params": params}));
            assert_eq!(r["ok"], true, "{command}: {r}");
        }
        let mut h = crate::scenario::Harness::new();
        let (id, mut last) = now(&mut h);
        assert!(!id.is_empty() && last > 0, "{id} {last}");
        // Reads and a selection leave it as it is (the view's own revision moves on a selection).
        let view = h.app.session.revision;
        h.call("document.inspect", json!({}));
        h.call("ui.inspect", json!({}));
        run(&mut h, "select.clear", json!({}));
        assert!(h.app.session.revision > view);
        assert_eq!(now(&mut h), (id.clone(), last));
        for (command, params) in [
            ("solid.box", json!({"length": 10, "width": 10, "height": 10})),
            ("parameters.add", json!({"name": "w", "expression": "12 mm"})),
            ("browser.visibility", json!({"folder": "bodies", "visible": false})),
            ("edit.undo", json!({})),
            ("edit.redo", json!({})),
        ] {
            run(&mut h, command, params);
            let (same, revision) = now(&mut h);
            assert_eq!(same, id, "{command} keeps the id");
            assert!(revision > last, "{command}: {revision} after {last}");
            assert_eq!(now(&mut h).1, revision, "asking again after {command}");
            last = revision;
        }
        // Another tab with the same name is another design; back on the first, its revision is
        // the one it had.
        h.call("ui.documents", json!({"action": "new"}));
        let tabs = h.call("ui.documents", json!({}))["result"]["documents"].clone();
        assert_eq!(tabs[0]["name"], tabs[1]["name"], "{tabs}");
        let (other, other_revision) = now(&mut h);
        assert_ne!(other, id);
        assert!(other_revision > last, "{other_revision} after {last}");
        h.call("ui.documents", json!({"action": "switch", "index": 0}));
        assert_eq!(now(&mut h), (id.clone(), last));
        // A design started in its place is another one too, and its revision is new.
        run(&mut h, "file.new", json!({}));
        let (fresh, revision) = now(&mut h);
        assert!(fresh != id && fresh != other, "{fresh}");
        assert!(revision > other_revision, "{revision} after {other_revision}");
    }

    /// #41617: a command's reply says the revision the design had right before and right after it,
    /// so a client sees that a person changed the design between two of its commands.
    #[test]
    fn a_commands_reply_says_the_revisions_around_it() {
        fn run(h: &mut crate::scenario::Harness, command: &str, params: Value) -> (u64, u64) {
            let r = h.call("engine.execute", json!({"command": command, "params": params}));
            (r["revisions"]["before"].as_u64().expect("before"), r["revisions"]["after"].as_u64().expect("after"))
        }
        let cube = |x: i32| json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0], "operation": "new"});
        let mut h = crate::scenario::Harness::new();
        let first = run(&mut h, "solid.box", cube(0));
        assert!(first.1 > first.0, "{first:?}");
        assert_eq!(h.call("document.revision", json!({}))["result"]["revision"], first.1);
        // A read, and a command that fails, leave it.
        assert_eq!(run(&mut h, "inspect.measure", json!({})), (first.1, first.1));
        assert_eq!(run(&mut h, "solid.extrude", json!({"sketch": "none", "distance": 1})), (first.1, first.1));
        // The person at the window makes a box: the next command starts from another revision.
        h.app.session.execute("solid.box", &cube(20)).expect("the person's box");
        let second = run(&mut h, "solid.box", cube(40));
        assert!(second.0 > first.1 && second.1 > second.0, "{first:?} {second:?}");
        // Only a single command's reply has them.
        assert!(h.call("document.inspect", json!({})).get("revisions").is_none());
    }

    /// The Assistant bridge (#23624) answers on the control channel, reads as a read where it only
    /// reads, refuses what it should, and has no method to approve for the person.
    #[test]
    fn the_assistant_bridge_is_routed_and_has_no_approval_method() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.ai_features = true;
        let list = h.call("assistant.list", json!({}));
        assert_eq!(list["ok"], true, "{list}");
        assert_eq!(list["result"]["tabs"].as_array().map(Vec::len), Some(1), "{list}");
        assert_eq!(list["result"]["tabs"][0]["active"], true, "{list}");
        let read = h.call("assistant.read", json!({}));
        assert_eq!(read["ok"], true, "{read}");
        assert_eq!(read["result"]["items"], json!([]), "{read}");
        let waited = h.call("assistant.wait", json!({}));
        assert_eq!(waited["ok"], true, "{waited}");
        assert_eq!(waited["result"]["timed_out"], false, "{waited}");
        assert_eq!(waited["result"]["items"], json!([]), "{waited}");
        assert_eq!(h.call("assistant.wait", json!({"timeout_ms": 120_001}))["ok"], false);
        assert_eq!(h.call("assistant.wait", json!({"document": "a", "documents": ["a"]}))["ok"], false);
        let reset = h.call("assistant.reset", json!({}));
        assert_eq!(reset["ok"], true, "{reset}");
        assert_eq!(reset["result"]["reset"], true, "{reset}");
        assert_eq!(h.call("assistant.reset", json!({"agent": "no-such-agent"}))["ok"], false);
        assert_eq!(h.call("assistant.send", json!({"prompt": "  "}))["ok"], false);
        assert_eq!(h.call("assistant.send", json!({}))["ok"], false, "a prompt is required");
        assert_eq!(h.call("assistant.read", json!({"limit": -1}))["ok"], false);
        assert_eq!(h.call("assistant.stop", json!({"document": "nothing"}))["ok"], false);
        for method in ["assistant.approve", "assistant.permission"] {
            let reply = h.call(method, json!({}));
            assert!(reply["error"].as_str().is_some_and(|e| e.contains("unknown method")), "{method}: {reply}");
        }
        h.app.preferences.ai_features = false;
        for (method, params) in [
            ("assistant.list", json!({})),
            ("assistant.read", json!({})),
            ("assistant.send", json!({"prompt": "hello"})),
            ("assistant.stop", json!({})),
            ("assistant.reset", json!({})),
            ("assistant.wait", json!({})),
        ] {
            let reply = h.call(method, params);
            assert_eq!(reply["ok"], false, "{method}: {reply}");
            assert!(reply["error"].as_str().is_some_and(|e| e.contains("turned off")), "{method}: {reply}");
        }
    }

    /// #6985: while a connection is subscribed, a frame publishes the active design as
    /// `document.revision` names it: the same after a selection, a new revision after an edit,
    /// another id on another tab; nothing while none is. `control.subscribe` answers what
    /// `document.revision` does, and a connection that waited through several changes is told
    /// only of the latest.
    #[test]
    fn subscribed_frames_publish_the_design() {
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;
        static WATCH: DocumentWatch = DocumentWatch::new();
        let now = || WATCH.current();
        let mut h = crate::scenario::Harness::new();
        publish_design(&mut h.app, &WATCH);
        assert_eq!(now(), None, "nobody subscribed");
        let counted = WATCH.join();
        let subscribed = h.call("control.subscribe", json!({}));
        assert_eq!(subscribed["result"], h.call("document.revision", json!({}))["result"], "{subscribed}");
        publish_design(&mut h.app, &WATCH);
        let (id, first) = now().unwrap();
        assert_eq!(json!({"document_id": id, "revision": first}), subscribed["result"]);
        h.call("engine.execute", json!({"command": "select.clear", "params": {}}));
        publish_design(&mut h.app, &WATCH);
        assert_eq!(now(), Some((id.clone(), first)), "a selection is no change");
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
        publish_design(&mut h.app, &WATCH);
        let (same, second) = now().unwrap();
        assert!(same == id && second > first, "{same} {second} after {first}");
        h.call("engine.execute", json!({"command": "edit.undo", "params": {}}));
        publish_design(&mut h.app, &WATCH);
        let third = now().unwrap().1;
        assert!(third > second, "{third} after {second}");
        let stop = AtomicBool::new(false);
        assert_eq!(WATCH.wait(&(id.clone(), first), &stop, Duration::ZERO), Some((id.clone(), third)));
        // New on a blank design reuses its tab: the box comes back first.
        h.call("engine.execute", json!({"command": "edit.redo", "params": {}}));
        h.call("ui.documents", json!({"action": "new"}));
        publish_design(&mut h.app, &WATCH);
        assert!(now().is_some_and(|(other, _)| other != id), "{:?}", now());
        drop(counted);
        assert!(!WATCH.subscribed());
    }

    /// #25965: a sketch drag run as the window runs its own (live frames, then `sketch.drag_end`)
    /// is published in progress from its first frame, also after a read. Its end publishes the
    /// same revision without it, which a subscribed connection is sent as a line of its own. A
    /// `control.subscribe` answered during the drag says so too.
    #[test]
    fn subscribed_frames_publish_a_drag_in_progress_and_its_end() {
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;
        static WATCH: DocumentWatch = DocumentWatch::new();
        let stop = AtomicBool::new(false);
        let now = || {
            let n = WATCH.next_live(&(String::new(), 0), false, u64::MAX, &stop, Duration::ZERO);
            (n.design.map(|(_, revision)| revision), n.in_progress)
        };
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        let counted = WATCH.join();
        let exec = |h: &mut crate::scenario::Harness, command: &str, params: Value| {
            let r = h.call("engine.execute", json!({"command": command, "params": params}));
            assert_eq!(r["ok"], true, "{command}: {r}");
            r
        };
        exec(&mut h, "sketch.create", json!({"plane": "XY"}));
        exec(&mut h, "sketch.line", json!({"points": [[0, 0], [20, 0]], "ids": ["l1"]}));
        publish_design(&mut h.app, &WATCH);
        let (Some(before), false) = now() else { panic!("{:?}", now()) };

        exec(&mut h, "sketch.drag", json!({"entity": "l1.end", "from": [20, 0], "to": [22, 3], "live": true}));
        publish_design(&mut h.app, &WATCH);
        let (Some(first), true) = now() else { panic!("{:?}", now()) };
        assert!(first > before, "{first} after {before}");
        exec(&mut h, "sketch.drag", json!({"entity": "l1.end", "from": [22, 3], "to": [24, 6], "live": true}));
        h.call("document.revision", json!({}));
        publish_design(&mut h.app, &WATCH);
        let (Some(second), true) = now() else { panic!("{:?}", now()) };
        assert!(second > first, "{second} after {first}");
        let subscribed = h.call("control.subscribe", json!({}));
        assert_eq!(subscribed["result"]["in_progress"], true, "{subscribed}");

        exec(&mut h, "sketch.drag_end", json!({}));
        publish_design(&mut h.app, &WATCH);
        assert_eq!(now(), (Some(second), false), "the end keeps the revision and ends the drag");
        let subscribed = h.call("control.subscribe", json!({}));
        assert!(subscribed["result"].get("in_progress").is_none(), "{subscribed}");
        drop(counted);
    }

    /// #25222: while a connection asked for the features that changed, each published revision
    /// carries the features, and two revisions compare to what a person did between them. A box
    /// whose width reads a parameter is changed when the parameter is; a cylinder after it, which
    /// rebuilds but reads nothing that changed, is not. Each feature is named with its component:
    /// the root, a component, a component inside it, and for a deleted feature the one it was in.
    /// A feature moved to another component is changed, in its new component.
    #[test]
    fn subscribed_frames_name_the_features_created_changed_and_deleted() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let mut h = crate::scenario::Harness::new();
        // The subscribe answer publishes on the app's watch: this test's.
        h.app.design_watch = &WATCH;
        let counted = WATCH.join_with(true);
        let subscribed = h.call("control.subscribe", json!({"changes": true}));
        let id = subscribed["result"]["document_id"].as_str().unwrap().to_string();
        let mut seen = (id, subscribed["result"]["revision"].as_u64().unwrap());
        let mut step = |h: &mut crate::scenario::Harness, command: &str, params: Value| {
            h.app.run(command, params).unwrap();
            publish_design(&mut h.app, &WATCH);
            let now = WATCH.current().unwrap();
            let changes = WATCH.changes(&seen, &now).unwrap().to_json();
            seen = now;
            changes
        };
        let last = |h: &crate::scenario::Harness| h.app.session.doc.features.last().map(|f| f.id).unwrap();
        // Each feature as (id, component).
        let named = |features: &[(u64, u64)]| features.iter().map(|&(id, component)| json!({"id": id, "component": component})).collect::<Vec<_>>();
        let lists = |c: &[(u64, u64)], m: &[(u64, u64)], x: &[(u64, u64)]| json!({"created": named(c), "changed": named(m), "deleted": named(x)});

        step(&mut h, "parameters.add", json!({"name": "w", "expression": "10", "unit": "mm"}));
        let made = step(&mut h, "solid.box", json!({"length": 10, "width": "w", "height": 10}));
        let block = last(&h);
        assert_eq!(made, lists(&[(block, 0)], &[], &[]));
        // A component, and a component inside it; each becomes the active one.
        step(&mut h, "component.create", json!({"name": "Outer"}));
        let outer = h.app.session.active_component;
        let made = step(&mut h, "solid.cylinder", json!({"base": [40, 0, 0], "radius": 5, "height": 10}));
        let cylinder = last(&h);
        assert_eq!(made, lists(&[(cylinder, outer)], &[], &[]));
        step(&mut h, "component.create", json!({"name": "Inner"}));
        let inner = h.app.session.active_component;
        assert!(outer != 0 && h.app.session.doc.components.iter().any(|c| c.id == inner && c.parent == outer), "Inner is inside Outer");
        let made = step(&mut h, "solid.box", json!({"length": 5, "width": 5, "height": 5}));
        let small = last(&h);
        assert_eq!(made, lists(&[(small, inner)], &[], &[]));

        assert_eq!(step(&mut h, "parameters.change", json!({"name": "w", "expression": "20"})), lists(&[], &[(block, 0)], &[]));
        assert_eq!(step(&mut h, "timeline.delete", json!({"feature": small})), lists(&[], &[], &[(small, inner)]), "deleted from Inner");
        assert_eq!(step(&mut h, "edit.undo", json!({})), lists(&[(small, inner)], &[], &[]), "undone: the box is back as it was");
        let moved = step(&mut h, "component.move_features", json!({"features": [block], "component": outer}));
        assert_eq!(moved, lists(&[], &[(block, outer)], &[]), "moved from the root to Outer");
        drop(counted);
    }

    /// The control events `watch` holds from `cursor` on; `cursor` moves past them.
    fn events_since(watch: &DocumentWatch, cursor: &mut u64) -> Vec<Value> {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let next = watch.next(&(String::new(), 0), *cursor, &stop, std::time::Duration::ZERO);
        *cursor = next.cursor;
        next.events
    }

    /// The payloads of the events named `event`, in order.
    fn named(events: &[Value], event: &str) -> Vec<Value> {
        events.iter().filter(|e| e["event"] == event).map(|e| e["params"].clone()).collect()
    }

    /// Does a payload's path name `path` (the same file, per `same_path`)?
    fn same_file(value: &Value, path: &std::path::Path) -> bool {
        value.as_str().is_some_and(|s| crate::documents::same_path(s, &path.to_string_lossy()))
    }

    /// `design.opened` and `design.closed`: a second tab is reported when it opens, with its path
    /// and read-only flag, and when it closes, with the path it last had. A design opened in place
    /// of the tab's own (`doc.open` run on the active design) reports a close for the old design
    /// and an open for the new one.
    #[test]
    fn a_tab_opening_and_closing_is_reported_with_its_path() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-design-events-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let second = dir.join("second.solidcraft");
        let mut other = solidcraft_engine_app::session();
        other.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        other.execute("file.save_as", &json!({"path": second.to_string_lossy()})).unwrap();
        let opened = || {
            let mut s = solidcraft_engine_app::session();
            s.execute("doc.open", &json!({"path": second.to_string_lossy()})).unwrap();
            s
        };
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        let sub = WATCH.join();
        let mut cursor = sub.from();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5}}));
        // The first frame of the subscription takes the open designs as they are.
        h.frames(1);
        let first = h.app.session.document_id.clone();

        crate::documents::open_tab(&mut h.app, opened()).unwrap();
        h.frames(1);
        let events = events_since(&WATCH, &mut cursor);
        let new = named(&events, "design.opened");
        assert_eq!(new.len(), 1, "{events:?}");
        assert!(named(&events, "design.closed").is_empty(), "{events:?}");
        assert!(same_file(&new[0]["path"], &second), "{}", new[0]);
        assert_eq!(new[0]["read_only"], false, "{}", new[0]);
        let id = new[0]["document_id"].clone();

        let closed = h.call("ui.documents", json!({"action": "close", "index": 1}));
        assert_eq!(closed["ok"], true, "{closed}");
        h.frames(1);
        let events = events_since(&WATCH, &mut cursor);
        let gone = named(&events, "design.closed");
        assert_eq!(gone.len(), 1, "{events:?}");
        assert_eq!(gone[0]["document_id"], id, "{}", gone[0]);
        assert!(same_file(&gone[0]["path"], &second), "{}", gone[0]);
        assert!(named(&events, "design.opened").is_empty(), "{events:?}");

        // In place: the tab keeps its place, and its design changes id.
        let swapped = h.call("engine.execute", json!({"command": "doc.open", "params": {"path": second.to_string_lossy()}}));
        assert_eq!(swapped["ok"], true, "{swapped}");
        h.frames(1);
        let events = events_since(&WATCH, &mut cursor);
        let (new, gone) = (named(&events, "design.opened"), named(&events, "design.closed"));
        assert_eq!((new.len(), gone.len()), (1, 1), "{events:?}");
        assert_eq!(gone[0]["document_id"], first.as_str(), "{}", gone[0]);
        assert!(same_file(&new[0]["path"], &second), "{}", new[0]);
        drop(sub);
    }

    /// Two requests run in one frame: a tab the first opens and the second closes is still
    /// reported opened and then closed.
    #[test]
    fn a_tab_opened_and_closed_in_one_frame_is_reported() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        // A blank active design would be reused by `new` instead of a tab opening.
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5}}));
        let sub = WATCH.join();
        let mut cursor = sub.from();
        h.frames(1);
        let (tx, rx) = std::sync::mpsc::channel();
        h.app.control_rx = Some(rx);
        let (open, opened) = ControlRequest::new("ui.documents", json!({"action": "new"}));
        let (close, closed) = ControlRequest::new("ui.documents", json!({"action": "close", "index": 1}));
        tx.send(open).unwrap();
        tx.send(close).unwrap();
        h.frame();
        let answered = |reply: Result<Value, _>| reply.map(|v| v["ok"].clone()).ok();
        assert_eq!((answered(opened.try_recv()), answered(closed.try_recv())), (Some(json!(true)), Some(json!(true))), "both in one frame");
        let events = events_since(&WATCH, &mut cursor);
        let (new, gone) = (named(&events, "design.opened"), named(&events, "design.closed"));
        assert_eq!((new.len(), gone.len()), (1, 1), "{events:?}");
        assert_eq!(new[0]["document_id"], gone[0]["document_id"], "{events:?}");
        drop(sub);
    }

    /// A design that one script starts and saves is reported opened before its save.
    #[test]
    fn a_design_is_reported_opened_before_its_save() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-design-events-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        let sub = WATCH.join();
        let mut cursor = sub.from();
        h.frames(1);
        let path = dir.join("order.solidcraft");
        let steps = json!([{"command": "file.new", "params": {}}, {"command": "file.save_as", "params": {"path": path.to_string_lossy()}}]);
        let v = h.call("engine.script", json!({"commands": steps}));
        assert_eq!(v["ok"], true, "{v}");
        let events = events_since(&WATCH, &mut cursor);
        let at = |name: &str| events.iter().position(|e| e["event"] == name);
        assert!(at("design.opened").is_some_and(|opened| at("design.saved").is_some_and(|saved| opened < saved)), "{events:?}");
        assert_eq!(named(&events, "design.opened")[0]["document_id"], named(&events, "design.saved")[0]["document_id"], "{events:?}");
        drop(sub);
    }

    /// `design.saved`: the first save of an untitled design has no `previous_path`; a Save As to
    /// another file names the file the design left.
    #[test]
    fn save_as_reports_the_file_it_left_and_a_first_save_has_none() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-design-events-saves-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (first, second) = (dir.join("first.solidcraft"), dir.join("second.solidcraft"));
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
        let sub = WATCH.join();
        let mut cursor = sub.from();
        let saved = h.call("engine.execute", json!({"command": "file.save_as", "params": {"path": first.to_string_lossy()}}));
        assert_eq!(saved["ok"], true, "{saved}");
        let events = events_since(&WATCH, &mut cursor);
        let s = named(&events, "design.saved");
        assert_eq!(s.len(), 1, "{events:?}");
        assert!(same_file(&s[0]["path"], &first), "{}", s[0]);
        assert!(s[0]["previous_path"].is_null(), "{}", s[0]);
        let saved = h.call("engine.execute", json!({"command": "file.save_as", "params": {"path": second.to_string_lossy()}}));
        assert_eq!(saved["ok"], true, "{saved}");
        let events = events_since(&WATCH, &mut cursor);
        let s = named(&events, "design.saved");
        assert_eq!(s.len(), 1, "{events:?}");
        assert!(same_file(&s[0]["path"], &second), "{}", s[0]);
        assert!(same_file(&s[0]["previous_path"], &first), "{}", s[0]);
        drop(sub);
    }

    /// `design.saved` for `file.save {path: other}`: the file it left is named as `previous_path`.
    #[test]
    fn file_save_to_another_path_names_the_file_it_left() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-design-events-file-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (first, second) = (dir.join("first.solidcraft"), dir.join("second.solidcraft"));
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
        let saved = h.call("engine.execute", json!({"command": "file.save_as", "params": {"path": first.to_string_lossy()}}));
        assert_eq!(saved["ok"], true, "{saved}");
        let sub = WATCH.join();
        let mut cursor = sub.from();
        let saved = h.call("engine.execute", json!({"command": "file.save", "params": {"path": second.to_string_lossy()}}));
        assert_eq!(saved["ok"], true, "{saved}");
        let events = events_since(&WATCH, &mut cursor);
        let s = named(&events, "design.saved");
        assert_eq!(s.len(), 1, "{events:?}");
        assert!(same_file(&s[0]["path"], &second), "{}", s[0]);
        assert!(same_file(&s[0]["previous_path"], &first), "{}", s[0]);
        drop(sub);
    }

    /// A batch that makes a new design and then fails is rolled back within the frame, so no tab
    /// is reported opened or closed.
    #[test]
    fn a_rolled_back_batch_reports_no_tab_change() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        let sub = WATCH.join();
        let mut cursor = sub.from();
        h.frames(1);
        // The extrude's distance fails when the step runs, after `file.new` has run (an unknown
        // command would be refused before any step).
        let steps = json!([{"command": "file.new", "params": {}}, {"command": "solid.extrude", "params": {"distance": "bogus +"}}]);
        let v = h.call("engine.batch", json!({"commands": steps}));
        assert_eq!((&v["result"]["completed"], &v["result"]["rolled_back"]), (&json!(1), &json!(true)), "{v}");
        h.frames(1);
        let events = events_since(&WATCH, &mut cursor);
        assert!(named(&events, "design.opened").is_empty(), "{events:?}");
        assert!(named(&events, "design.closed").is_empty(), "{events:?}");
        drop(sub);
    }

    /// Nobody subscribed: nothing is kept, and a subscriber starts with no events from before.
    #[test]
    fn nothing_is_kept_while_nobody_is_subscribed() {
        static WATCH: DocumentWatch = DocumentWatch::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-design-events-idle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.design_watch = &WATCH;
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}));
        let saved = h.call("engine.execute", json!({"command": "file.save_as", "params": {"path": dir.join("idle.solidcraft").to_string_lossy()}}));
        assert_eq!(saved["ok"], true, "{saved}");
        h.frames(2);
        assert!(h.app.open_designs_seen.is_none());
        let sub = WATCH.join();
        let mut cursor = sub.from();
        assert!(events_since(&WATCH, &mut cursor).is_empty());
        drop(sub);
    }

    /// #19886: a drawing created or opened over the control channel (MCP) is shown in Drawing,
    /// as File › New Drawing shows it. The sheet view opens it (#20937), also while a sketch is
    /// being edited: the sketch stays open in its own view.
    #[test]
    fn a_drawing_opened_over_control_is_shown_in_drawing() {
        let mut h = crate::scenario::Harness::new();
        let workspace = |h: &mut crate::scenario::Harness| h.call("ui.workspace", json!({}))["result"]["workspace"].clone();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 40, "width": 20, "height": 3}}));
        let created = h.call("engine.execute", json!({"command": "drawing.create", "params": {}}));
        assert_eq!(created["ok"], true, "{created}");
        assert_eq!(workspace(&mut h), "drawing", "drawing.create shows the drawing");
        h.call("ui.workspace", json!({"workspace": "design"}));
        let id = created["result"]["id"].clone();
        let opened = h.call("engine.execute", json!({"command": "drawing.open", "params": {"drawing": id}}));
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!(workspace(&mut h), "drawing", "drawing.open shows the drawing");
        h.call("ui.workspace", json!({"workspace": "design"}));
        h.call("engine.execute", json!({"command": "sketch.create", "params": {"plane": "XY"}}));
        let opened = h.call("engine.execute", json!({"command": "drawing.open", "params": {"drawing": id}}));
        assert_eq!(opened["ok"], true, "{opened}");
        assert_eq!(workspace(&mut h), "drawing", "drawing.open shows the drawing during a sketch too");
        assert!(h.app.session.active_sketch.is_some(), "the sketch is still being edited");
    }

    /// #3750: the "Recover unsaved design?" prompt is `ui.inspect`'s `dialog`, and `ui.recover`
    /// answers it without clicking: Discard deletes the autosave and closes the prompt.
    #[test]
    fn inspect_reports_the_recovery_prompt_and_ui_recover_discards() {
        use solidcraft_engine::recovery::{Autosaver, orphans};
        let dir = std::env::temp_dir().join(format!("solidcraft-recover-prompt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // An app that crashed with an unsaved box: its autosave is left unlocked.
        let mut crashed = solidcraft_engine_app::session();
        crashed.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut a = Autosaver::new(&dir, std::time::Duration::from_secs(3600)).unwrap();
        assert!(a.save(&crashed).unwrap());
        drop(a);
        let mut h = crate::scenario::Harness::new();
        crate::recovery_ui::start(&mut h.app, &dir, std::time::Duration::from_secs(3600));
        h.frames(2);
        let d = &h.call("ui.inspect", json!({}))["result"]["dialog"];
        assert_eq!(d["kind"], "recover_unsaved", "{d}");
        assert_eq!(d["actions"], json!(["recover", "discard", "later"]));
        assert_eq!(d["designs"][0]["features"], 1, "{d}");
        let id = d["designs"][0]["id"].as_str().unwrap().to_string();
        let r = h.call("ui.recover", json!({"action": "discard", "id": id}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(h.call("ui.inspect", json!({}))["result"]["dialog"].is_null());
        assert!(orphans(&dir).iter().all(|e| e.id != id), "the autosave is deleted");
        drop(h);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A non-string `id` is refused (it is not "the first one"), and a recover the open-design
    /// limit refuses keeps its entry offered.
    #[test]
    fn ui_recover_refuses_a_non_string_id_and_keeps_an_entry_the_limit_refuses() {
        use solidcraft_engine::recovery::{Autosaver, orphans};
        let dir = std::env::temp_dir().join(format!("solidcraft-recover-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut crashed = solidcraft_engine_app::session();
        crashed.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut a = Autosaver::new(&dir, std::time::Duration::from_secs(3600)).unwrap();
        assert!(a.save(&crashed).unwrap());
        drop(a);
        let mut h = crate::scenario::Harness::new();
        crate::recovery_ui::start(&mut h.app, &dir, std::time::Duration::from_secs(3600));
        h.frames(2);
        let id = h.app.recoverable[0].id.clone();
        let r = h.call("ui.recover", json!({"action": "discard", "id": 0}));
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().is_some_and(|e| e.contains("string")), "{r}");
        assert_eq!(h.app.recoverable.len(), 1, "nothing was discarded");
        assert!(orphans(&dir).iter().any(|e| e.id == id));
        // Full: 32 designs open and the active one is not blank.
        for _ in 1..crate::documents::MAX_OPEN {
            crate::documents::new_tab(&mut h.app);
        }
        h.app.session.path = Some("occupied.sc".into());
        let r = h.call("ui.recover", json!({"action": "recover", "id": id}));
        assert_eq!(r["ok"], false, "{r}");
        assert!(r["error"].as_str().is_some_and(|e| e.contains("too many open designs")), "{r}");
        assert_eq!(h.app.recoverable.len(), 1, "the entry is still offered");
        assert!(h.call("ui.inspect", json!({}))["result"]["dialog"]["designs"][0]["id"] == id.as_str());
        drop(h);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn render(app: &mut SolveApp, path: &std::path::Path) -> Vec<u8> {
        let (req, _rx) = ControlRequest::new("ui.render", json!({"path": path.to_string_lossy(), "width": 200, "height": 140}));
        match handle(app, &crate::fonts::test_context(), &req) {
            Outcome::Done(v) => assert_eq!(v["ok"], true, "{v}"),
            Outcome::Screenshot { .. } | Outcome::Deferred => panic!("ui.render took a screenshot"),
        }
        std::fs::read(path).unwrap()
    }

    /// `ui.render`'s `fit` frames what the picture shows, with `isolate` that body alone: the same
    /// picture as a fitted one of a design that shows nothing else. The window's view stays.
    #[test]
    fn a_fitted_model_render_frames_the_bodies_it_shows() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "Near"})).unwrap();
        let far = json!({"length": 10, "width": 10, "height": 10, "corner": [900, 0, 0], "operation": "new", "body_name": "Far"});
        s.execute("solid.box", &far).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        app.fit_view();
        let dir = std::env::temp_dir().join(format!("solidcraft-render-fit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fit.png");
        let picture = |app: &mut SolveApp, extra: Value| {
            let mut p = json!({"path": path.to_string_lossy(), "width": 200, "height": 140, "grid": false, "axes": false});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let (req, _rx) = ControlRequest::new("ui.render", p);
            match handle(app, &crate::fonts::test_context(), &req) {
                Outcome::Done(v) => assert_eq!(v["ok"], true, "{v}"),
                Outcome::Screenshot { .. } | Outcome::Deferred => panic!("ui.render took a screenshot"),
            }
            std::fs::read(&path).unwrap()
        };
        let view = json!(app.cam);
        let fitted = picture(&mut app, json!({"isolate": ["Far"], "fit": true}));
        assert_eq!(json!(app.cam), view, "the window's view stays");
        assert_ne!(fitted, picture(&mut app, json!({"isolate": ["Far"]})), "unfitted, it is a speck in the design's view");
        app.session.execute("browser.visibility", &json!({"visible": true, "isolate": true, "items": ["Far"]})).unwrap();
        assert_eq!(fitted, picture(&mut app, json!({"fit": true})), "as if the design showed nothing else");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `ui.render` draws in the window's theme (#974): its background is the viewport's, light
    /// or dark, and with the 3D view in the other theme's colours, the view's (#4146).
    #[test]
    fn model_render_is_in_the_windows_theme() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let dir = std::env::temp_dir().join(format!("solidcraft-render-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        use crate::theme::ViewportTheme;
        for (window, view) in
            [(false, ViewportTheme::Theme), (true, ViewportTheme::Theme), (true, ViewportTheme::Light), (false, ViewportTheme::Dark)]
        {
            app.ui.dark = window;
            app.preferences.viewport_theme = view;
            let dark = app.viewport_dark();
            let theme = format!("{window}-{}", view.id());
            let png = render(&mut app, &dir.join(format!("{theme}.png")));
            let img = image::load_from_memory(&png).unwrap().to_rgba8();
            // The top row is the background's top: its most common colour.
            let mut counts = std::collections::HashMap::new();
            for x in 0..img.width() {
                *counts.entry(img.get_pixel(x, 0).0).or_insert(0) += 1;
            }
            let top = counts.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c).unwrap();
            let want = if dark { solidcraft_theme::Tokens::dark() } else { solidcraft_theme::Tokens::light() }.viewport_top;
            let near = top.iter().zip([want.r(), want.g(), want.b()]).all(|(a, b)| a.abs_diff(b) <= 2);
            assert!(near, "{theme}: the render's top row is {top:?}, the view's background {want:?}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A model render shows the section the window shows: the open Section Analysis dialog's
    /// preview too, not only a committed `inspect.section`.
    #[test]
    fn model_render_shows_the_section_dialog_preview() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let dir = std::env::temp_dir().join(format!("solidcraft-render-section-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let whole = render(&mut app, &dir.join("whole.png"));
        app.session.selection = vec![Sel::Plane { name: "XZ".into(), feature: None }];
        app.start("inspect.section");
        let Some(crate::dialogs::Kind::Section { offset, .. }) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no section dialog") };
        *offset = "15 mm".into();
        assert!(app.session.section.is_empty() && !crate::viewport::section_planes(&app).is_empty());
        let preview = render(&mut app, &dir.join("preview.png"));
        assert!(whole != preview, "the model render ignores the section the window shows");
        // Committed, it renders the same.
        app.run("inspect.section", json!({"plane": "XZ", "offset": 15})).unwrap();
        app.dialog = None;
        assert!(render(&mut app, &dir.join("committed.png")) == preview, "the committed section renders differently");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn model_render_cosmetic_threads_preserve_section_hatch_preview() {
        // Test change: cosmetic thread markings are always drawn now (owner, 2026-12-14), so the
        // loop over the removed `cosmetic_threads` setting is gone; the hatch checks are unchanged.
        let mut app = SolveApp::new(Session::default(), Services::default());
        for hatch in [false, true] {
            app.session.section_hatch = hatch;
            assert_eq!(view_scene(&app, Default::default()).unwrap().plain_cap, !hatch);
            app.session.selection = vec![Sel::Plane { name: "XZ".into(), feature: None }];
            app.start("inspect.section");
            let Some(crate::dialogs::Kind::Section { hatch: preview_hatch, .. }) = app.dialog.as_mut().map(|d| &mut d.kind) else {
                panic!("no section dialog")
            };
            *preview_hatch = !hatch;
            assert_eq!(view_scene(&app, Default::default()).unwrap().plain_cap, hatch, "the preview's hatch overrides the session");
            app.dialog = None;
        }
    }

    /// `ui.render` with extra request parameters.
    /// A `ui.render` of `app` to `path` with `extra` parameters: the PNG, and what drew it.
    fn render_with(app: &mut SolveApp, path: &std::path::Path, extra: serde_json::Value) -> (Vec<u8>, String) {
        let mut params = json!({"path": path.to_string_lossy(), "width": 200, "height": 140});
        for (k, v) in extra.as_object().into_iter().flatten() {
            params[k.as_str()] = v.clone();
        }
        let (req, _rx) = ControlRequest::new("ui.render", params);
        let renderer = match handle(app, &crate::fonts::test_context(), &req) {
            Outcome::Done(v) => {
                assert_eq!(v["ok"], true, "{v}");
                v["result"]["renderer"].as_str().or(v["renderer"].as_str()).unwrap_or("unknown").to_string()
            }
            Outcome::Screenshot { .. } | Outcome::Deferred => panic!("ui.render took a screenshot"),
        };
        (std::fs::read(path).unwrap(), renderer)
    }

    /// A model render draws the ground grid (it cuts through a part that straddles Z 0) and the
    /// origin's axes as the window does, by the Grid and Origin switches, and `grid` and `axes`
    /// in the request say otherwise for that render.
    #[test]
    fn model_render_follows_the_grid_and_origin_switches_unless_asked() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "corner": [10, -15, -10]})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        app.preferences.hide_origin = crate::prefs::OriginDisplay::Shown;
        app.cam.set_view(solidcraft_viewport::StandardView::Front);
        let dir = std::env::temp_dir().join(format!("solidcraft-render-guides-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.png");
        // Every picture is compared byte for byte, so each must come from the same renderer.
        let drawn_by = std::cell::RefCell::new(Vec::new());
        let shot = |app: &mut SolveApp, extra: serde_json::Value| {
            let (png, renderer) = render_with(app, &path, extra);
            drawn_by.borrow_mut().push(renderer);
            png
        };
        let all = shot(&mut app, json!({}));
        let no_grid = shot(&mut app, json!({"grid": false}));
        let no_axes = shot(&mut app, json!({"axes": false}));
        let bare = shot(&mut app, json!({"grid": false, "axes": false}));
        let pictures = [&all, &no_grid, &no_axes, &bare];
        for (i, a) in pictures.iter().enumerate() {
            for b in &pictures[i + 1..] {
                assert!(a != b, "two of the pictures are the same");
            }
        }
        // A picture that is not the one expected: both are kept, with how much they differ, so a
        // failure that does not come back on a rerun still leaves its evidence.
        let same = |step: &str, got: Vec<u8>, want: &Vec<u8>| {
            if got == *want {
                return;
            }
            let kept = std::env::temp_dir().join(format!("solidcraft-render-guides-failed-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&kept);
            let _ = std::fs::write(kept.join(format!("{step}-got.png")), &got);
            let _ = std::fs::write(kept.join(format!("{step}-want.png")), want);
            let differ = match (image::load_from_memory(&got), image::load_from_memory(want)) {
                (Ok(a), Ok(b)) if a.width() == b.width() && a.height() == b.height() => {
                    let (a, b) = (a.to_rgba8(), b.to_rgba8());
                    format!("{} of {} pixels differ", a.pixels().zip(b.pixels()).filter(|(x, y)| x != y).count(), a.width() * a.height())
                }
                (Ok(a), Ok(b)) => format!("{}×{} against {}×{}", a.width(), a.height(), b.width(), b.height()),
                _ => "a picture does not decode".to_string(),
            };
            panic!("{step}: not the picture expected ({differ}; drawn by {:?}); both kept in {}", drawn_by.borrow(), kept.display());
        };
        // With the Grid switch off the render has no grid, and `grid: true` brings it back.
        app.ui.show_grid = false;
        same("grid-off", shot(&mut app, json!({})), &no_grid);
        same("grid-off-asked-on", shot(&mut app, json!({"grid": true})), &all);
        // With the Origin off too it has neither; `axes: true` puts the axes back.
        app.set_origin_shown(false);
        same("both-off", shot(&mut app, json!({})), &bare);
        same("both-off-axes-asked-on", shot(&mut app, json!({"axes": true})), &no_grid);
        // The Origin and the Grid back on: the first picture again.
        app.ui.show_grid = true;
        app.set_origin_shown(true);
        same("both-on-again", shot(&mut app, json!({})), &all);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A model render draws the marks of a cosmetic thread, as the window does, and
    /// `threads: false` leaves them out of that render.
    #[test]
    fn model_render_draws_thread_marks_unless_asked_not_to() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.cylinder", &json!({"diameter": 6.35, "height": 20, "base": [0, 0, 0]})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        app.cam.set_view(solidcraft_viewport::StandardView::Front);
        app.cam.target = cad_values::Vec3::new(0.0, 0.0, 10.0);
        app.cam.distance = 40.0;
        let dir = std::env::temp_dir().join(format!("solidcraft-render-threads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("shot.png");
        let smooth = render_with(&mut app, &path, json!({})).0;
        app.session.execute("solid.thread", &json!({"face": [3.175, 0, 10], "series": "acme", "designation": "1/4-16 ACME"})).unwrap();
        let marked = render_with(&mut app, &path, json!({})).0;
        assert!(marked != smooth, "the marks are drawn by default");
        assert!(render_with(&mut app, &path, json!({"threads": true})).0 == marked, "`threads: true` is the default");
        assert!(render_with(&mut app, &path, json!({"threads": false})).0 == smooth, "`threads: false` leaves the marks out");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every part of a scene, to tell two scenes apart (`Scene` has no `PartialEq`).
    fn scene_parts(scene: &solidcraft_viewport::Scene) -> String {
        use std::fmt::Write;
        let mut s = String::new();
        for m in &scene.meshes {
            let (mesh, values) = (&m.mesh, &m.values);
            let _ = writeln!(
                s,
                "mesh {mesh:?} {:?} {:?} {:?} {} {} {} {:?} {values:?} {}",
                m.color, m.face_colors, m.finish, m.opacity, m.shown, m.closed, m.hatch, m.motion_slot
            );
        }
        for (kind, lines) in [("line", &scene.lines), ("grid", &scene.grid)] {
            for l in lines {
                let _ = writeln!(s, "{kind} {:?} {:?} {} {} {} {}", l.points, l.color, l.alpha, l.width, l.on_top, l.motion_slot);
            }
        }
        let _ = write!(
            s,
            "{:?} {:?} {} {} {:?} {:?} {:?} {} {:?} {:?}",
            scene.background,
            scene.background_middle,
            scene.transparent,
            scene.radius,
            scene.clip,
            scene.clip_hatch,
            scene.cap,
            scene.plain_cap,
            scene.part_hatch,
            scene.analysis
        );
        s
    }

    /// A `ui.render` drawn beside the window builds, from its copy of the design, the scene the
    /// window builds drawing it itself, whatever the view shows: a selection, Surface Types, the
    /// components' colours, a surface analysis and its curves, a hidden body, a joint drag's
    /// frame, the Section Analysis dialog's preview.
    #[test]
    fn a_model_render_beside_the_window_builds_the_windows_scene() {
        let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
        app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
        app.run("component.create", json!({"name": "Slider"})).unwrap();
        app.run("solid.box", json!({"corner": [50, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new_body"})).unwrap();
        // A curved face: Surface Types leaves planes in the body's colour.
        app.run("solid.cylinder", json!({"radius": 5, "height": 10, "base": [20, 60, 0], "operation": "new_body"})).unwrap();
        app.session.settle_feature_checks(true);
        let asked = json!({"width": 64, "height": 48, "axes": true});
        let (req, _reply) = ControlRequest::new("ui.render", asked.clone());
        let same = |app: &mut SolveApp, what: &str| {
            let here = model_render(app, super::params::parse(&asked).unwrap());
            let here = scene_parts(&here.look.scene(&app.session, &here.cam).unwrap());
            let beside = ui_render_beside(app, &req).unwrap_or_else(|| panic!("{what}: drawn on the window's thread"));
            let beside = scene_parts(&beside.render.look.scene(&beside.copy, &beside.render.cam).unwrap());
            assert!(here == beside, "{what}: the copy builds another scene");
            here
        };
        let plain = same(&mut app, "the design");
        app.session.selection = vec![Sel::Body { name: "Body1".into() }];
        assert!(same(&mut app, "a selection") != plain);
        app.session.selection.clear();
        app.session.surface_types = true;
        assert!(same(&mut app, "Surface Types") != plain);
        app.session.surface_types = false;
        app.session.colored_components = Some(());
        assert!(same(&mut app, "the components' colours") != plain);
        app.session.colored_components = None;
        app.session.analysis = Some(solidcraft_engine::SurfaceAnalysis::Zebra { stripes: 12.0, light: None });
        app.session.isocurves = vec![solidcraft_engine::IsoPick { body: "Body1".into(), at: cad_values::Vec3::new(20.0, 15.0, 20.0), count: 3 }];
        assert!(same(&mut app, "a surface analysis and its curves") != plain);
        app.session.analysis = None;
        app.session.isocurves.clear();
        app.run("browser.visibility", json!({"items": ["Body1"], "visible": false})).unwrap();
        assert!(same(&mut app, "a hidden body") != plain);
        app.run("browser.visibility", json!({"items": ["Body1"], "visible": true})).unwrap();
        let occurrence = app.session.doc.occurrences[0].clone();
        let mut moved = occurrence.transform;
        moved[3][0] += 25.0;
        app.session.drag_preview = Some(solidcraft_engine::DragPreview {
            design: std::sync::Arc::clone(&app.session.doc),
            moves: [(occurrence.id, moved)].into_iter().collect(),
        });
        assert!(same(&mut app, "a joint drag's frame") != plain);
        app.session.drag_preview = None;
        app.session.selection = vec![Sel::Plane { name: "XZ".into(), feature: None }];
        app.start("inspect.section");
        let Some(crate::dialogs::Kind::Section { offset, .. }) = app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no section dialog") };
        *offset = "15 mm".into();
        assert!(same(&mut app, "the Section Analysis dialog's preview") != plain);
        app.dialog = None;
        // A Thickness analysis is drawn on the window's thread, which shows only what is measured.
        app.session.analysis = Some(solidcraft_engine::SurfaceAnalysis::Thickness {
            min: 1.0,
            max: None,
            method: solidcraft_engine::ThicknessMethod::Ray,
            focus: false,
            edge_margin: 0.0,
        });
        assert!(ui_render_beside(&mut app, &req).is_none());
    }

    /// A model render while the design's feature checks run is drawn on the window's thread; once
    /// they have ended, though nothing has settled them yet (a design gone to a background tab
    /// with its checks running), the render settles them and is drawn beside the window.
    #[test]
    fn a_model_render_beside_the_window_settles_checks_that_have_ended() {
        let mut app = SolveApp::new(solidcraft_engine_app::session(), Services::default());
        app.run("solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": 20})).unwrap();
        app.session.settle_feature_checks(true);
        let (req, _reply) = ControlRequest::new("ui.render", json!({"width": 64, "height": 48}));
        let end = app.session.model.running_feature_checks_for_tests(std::time::Duration::ZERO);
        assert!(ui_render_beside(&mut app, &req).is_none(), "drawn here while the checks run");
        assert!(app.session.model.checking_features());
        end();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while ui_render_beside(&mut app, &req).is_none() {
            assert!(std::time::Instant::now() < deadline, "checks that have ended keep the render on the window's thread");
            std::thread::yield_now();
        }
        assert!(!app.session.model.checking_features(), "the render settled the checks");
    }

    fn batch(h: &mut crate::scenario::Harness, params: serde_json::Value) -> serde_json::Value {
        h.call("engine.batch", params)
    }

    fn inspect(h: &mut crate::scenario::Harness) -> serde_json::Value {
        h.call("document.inspect", json!({}))["result"].clone()
    }

    /// Timing fields (`ms`) differ from run to run.
    fn without_timings(v: &serde_json::Value) -> serde_json::Value {
        match v {
            serde_json::Value::Object(o) => o.iter().filter(|(k, _)| *k != "ms").map(|(k, v)| (k.clone(), without_timings(v))).collect(),
            serde_json::Value::Array(a) => a.iter().map(without_timings).collect(),
            v => v.clone(),
        }
    }

    /// What `command` answers without parameters: `revisions`, beside it in the reply, counts for
    /// each session on its own, so two sessions' replies differ there.
    fn answer(h: &mut crate::scenario::Harness, command: &str) -> serde_json::Value {
        let reply = h.call("engine.execute", json!({"command": command, "params": {}}));
        assert_eq!(reply["ok"], true, "{command}: {reply}");
        reply["result"].clone()
    }

    /// A step of a long design leaves its components unplaced: the first-body fit's check
    /// (`execute`) looks at the undo history before placing the world, which used to place
    /// every component's bodies after every step of a batch.
    #[test]
    fn a_step_does_not_place_the_world_for_the_first_body_fit() {
        let mut h = crate::scenario::Harness::new();
        // The harness call settles frames, which legitimately place the world for drawing.
        let steps = super::params::parse(&json!({"commands": [
            {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "Cube"}},
            {"command": "component.from_bodies", "params": {"bodies": ["Cube"]}},
            {"command": "occurrence.copy", "params": {"component": "Cube", "translate": [0, 40, 0]}},
        ]}))
        .expect("batch params");
        let Outcome::Done(v) = super::batch(&mut h.app, steps) else {
            panic!("a command batch cannot be a screenshot");
        };
        assert!(v["result"].get("failed").is_none(), "{v}");
        assert!(h.app.session.undo.len() > 2, "past the first-body fit");
        // Straight to `execute`, with no frame: drawing places the world too.
        assert!(h.app.session.cached_world_state().is_none());
        let camera = h.app.cam;
        let document = h.app.session.doc.clone();
        let history = (h.app.session.undo.len(), h.app.session.redo.len());
        let r = super::execute(&mut h.app, "select.clear", json!({}));
        assert!(r.is_ok(), "{r:?}");
        assert!(h.app.session.cached_world_state().is_none(), "clearing selection placed the components before the command");
        assert_eq!(h.app.cam, camera);
        assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), history);
        let r = super::execute(&mut h.app, "solid.sphere", json!({"radius": 3, "center": [80, 0, 0], "operation": "new"}));
        assert!(r.is_ok(), "{r:?}");
        assert!(h.app.session.cached_world_state().is_none(), "the step placed the components again");
        assert_eq!(crate::open_meshing::session_world(&h.app.session).bodies.len(), 3);
    }

    #[test]
    fn excluded_control_view_commands_leave_a_cold_component_world_unplaced() {
        for id in ["view.grid", "VIEW.GRID", "view.tool.zoom", "VIEW.TOOL.ZOOM"] {
            let mut saved = solidcraft_engine_app::session();
            saved.execute("solid.box", &json!({"length":10,"width":10,"height":10,"body_name":"Cube"})).unwrap();
            saved.execute("component.from_bodies", &json!({"bodies":["Cube"]})).unwrap();
            let mut h = crate::scenario::Harness::new();
            h.app.session = Session::opened((*saved.doc).clone(), None);
            assert_eq!(h.app.session.undo.len(), 0, "history permits fitting, so only the command exclusion can prevent placement");
            assert!(!h.app.session.doc.occurrences.is_empty());
            assert!(h.app.session.cached_world_state().is_none());
            let camera = h.app.cam;
            let document = h.app.session.doc.clone();
            let r = super::execute(&mut h.app, id, json!({"on":false}));
            assert!(r.is_ok(), "{r:?}");
            assert_eq!(r.unwrap()["on"], false, "the engine accepted {id}");
            if id == "view.grid" {
                assert!(!h.app.ui.show_grid);
            }
            assert!(h.app.session.cached_world_state().is_none(), "{id} placed a world it cannot fit");
            assert_eq!(h.app.cam, camera);
            assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
            assert!(h.app.session.undo.is_empty() && h.app.session.redo.is_empty());
        }
    }

    /// #743: a batch is one request through the app's queue, answered within a frame, however
    /// many steps it has.
    #[test]
    fn engine_batch_runs_in_one_frame() {
        let mut h = crate::scenario::Harness::new();
        let steps: Vec<_> = (0..40)
            .flat_map(|_| [json!({"command": "sketch.create", "params": {"plane": "XY"}}), json!({"command": "sketch.finish", "params": {}})])
            .collect();
        let (v, frames) = h.call_queued("engine.batch", json!({"commands": steps}));
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["result"]["completed"], 80, "{v}");
        assert_eq!(v["result"]["results"].as_array().map(Vec::len), Some(80));
        assert!(v["result"].get("failed").is_none(), "{v}");
        assert!(frames <= 2, "a batch of 80 steps took {frames} frames");
        assert_eq!(inspect(&mut h)["sketches"].as_array().map(Vec::len), Some(40));
    }

    /// A batch's run of `timeline.edit` steps evaluates the design once, at its last edit, and
    /// leaves it as the same edits one by one do; a run with a failing edit is run again step by
    /// step after the rollback, so the reply still names the edit that failed.
    #[test]
    fn a_batch_run_of_edits_evaluates_the_design_once() {
        let mut h = crate::scenario::Harness::new();
        let v = batch(
            &mut h,
            json!({"commands": [
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "A"}},
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}},
            ]}),
        );
        assert!(v["result"].get("failed").is_none(), "{v}");
        let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        let [a, b] = ids[..] else { panic!("two boxes: {ids:?}") };
        let edits = |ha: &str, hb: &str| {
            json!({"commands": [
                {"command": "timeline.edit", "params": {"feature": a, "set": {"height": ha}}},
                {"command": "timeline.edit", "params": {"feature": b, "set": {"height": hb}}},
            ]})
        };
        let v = batch(&mut h, edits("20", "30"));
        assert!(v["result"].get("failed").is_none(), "{v}");
        let results = v["result"]["results"].as_array().cloned().unwrap_or_default();
        assert_eq!(results.len(), 2, "{v}");
        assert_eq!(results[0]["recomputed"], 0, "the first edit leaves the design to the second: {v}");
        assert_eq!(results[1]["recomputed"], 2, "the second evaluates both boxes at once: {v}");
        let volume = |h: &mut crate::scenario::Harness| {
            h.call("engine.execute", json!({"command": "inspect.measure", "params": {}}))["result"]["total"]["volume_mm3"].as_f64()
        };
        assert!(volume(&mut h).is_some_and(|v| (v - 5000.0).abs() < 1e-6), "{:?}", volume(&mut h));
        // A box of no height fails: the step that sent it is named, and the design is back.
        let v = batch(&mut h, edits("25", "0"));
        assert_eq!(v["result"]["failed"]["index"], 1, "{v}");
        assert_eq!(v["result"]["rolled_back"], true, "{v}");
        assert!(volume(&mut h).is_some_and(|v| (v - 5000.0).abs() < 1e-6), "rolled back: {:?}", volume(&mut h));
        assert!(!h.app.session.defers_edit_refresh());
    }

    /// #39688: a batch's run of `sketch.move_points` steps that name their sketch evaluates the
    /// design once and answers as the same steps run one by one; a run with a step that is refused
    /// names that step and puts the design back whole.
    #[test]
    fn a_batch_run_of_sketch_moves_evaluates_the_design_once() {
        let plates = || {
            let mut h = crate::scenario::Harness::new();
            let steps: Vec<_> = [("First", 0), ("Second", 100)]
                .into_iter()
                .flat_map(|(name, x)| {
                    [
                        json!({"command": "sketch.create", "params": {"plane": "XY", "name": name}}),
                        json!({"command": "sketch.line", "params": {"points": [[x, 0], [x + 40, 0], [x + 40, 30], [x, 30]], "closed": true}}),
                        json!({"command": "sketch.finish", "params": {}}),
                        json!({"command": "solid.extrude", "params": {"sketch": name, "distance": 10, "operation": "new"}}),
                    ]
                })
                .collect();
            let v = batch(&mut h, json!({"commands": steps}));
            assert!(v["result"].get("failed").is_none(), "{v}");
            h
        };
        let volume = |h: &mut crate::scenario::Harness| {
            h.call("engine.execute", json!({"command": "inspect.measure", "params": {}}))["result"]["total"]["volume_mm3"].as_f64()
        };
        let step = |sketch: &str, near: [i32; 2], to: [i32; 2]| json!({"command": "sketch.move_points", "params": {"sketch": sketch, "moves": [{"near": near, "to": to}]}});
        let moves = json!({"commands": [
            step("First", [40, 30], [50, 30]),
            step("First", [50, 30], [60, 30]),
            step("Second", [140, 30], [140, 40]),
        ]});

        let mut h = plates();
        let (evaluations, undo) = (h.app.session.evaluation_count(), h.app.session.undo.len());
        let v = batch(&mut h, moves.clone());
        assert!(v["result"].get("failed").is_none(), "{v}");
        assert_eq!(h.app.session.evaluation_count() - evaluations, 1, "one evaluation for the run: {v}");
        assert_eq!(h.app.session.undo.len(), undo + 3, "an undo step for each move");
        // 24000 mm³, and triangles of 20 × 30 / 2 and 10 × 40 / 2 mm², 10 high.
        assert!(volume(&mut h).is_some_and(|v| (v - 29000.0).abs() < 1e-6), "{:?}", volume(&mut h));
        let mut single = plates();
        let q = super::params::parse(&moves).expect("batch params");
        let Outcome::Done(one_by_one) = super::batch_steps(&mut single.app, &q, false) else { panic!("answered at once") };
        assert_eq!(v["result"]["results"], one_by_one["result"]["results"]);

        // The last step finds no point: it is named, and no move of the run stays.
        let before = h.app.session.doc.clone();
        let refused =
            json!({"commands": [step("First", [60, 30], [70, 30]), step("Second", [140, 40], [140, 50]), step("Second", [0, 500], [1, 1])]});
        let v = batch(&mut h, refused);
        assert_eq!(v["result"]["failed"]["index"], 2, "{v}");
        assert_eq!(v["result"]["rolled_back"], true, "{v}");
        assert!(*before == *h.app.session.doc, "the design is as it was before the batch");
        assert_eq!(h.app.session.undo.len(), undo + 3);
        assert!(volume(&mut h).is_some_and(|v| (v - 29000.0).abs() < 1e-6), "{:?}", volume(&mut h));
        assert!(!h.app.session.defers_edit_refresh());
    }

    /// #28253: a failing grouped `timeline.edit` run restores only to the checkpoint taken before
    /// that run, so earlier steps `0..k` are not re-executed when isolating the failing step, while
    /// still matching the exact failing index/error and rolling back the whole batch on failure.
    #[test]
    fn a_failing_grouped_edit_run_replays_from_its_run_checkpoint_without_rerunning_earlier_steps() {
        let setup_two_boxes = |h: &mut crate::scenario::Harness| -> (u64, u64) {
            let v = batch(
                h,
                json!({"commands": [
                    {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "A"}},
                    {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}},
                ]}),
            );
            assert!(v["result"].get("failed").is_none(), "{v}");
            let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
            let [a, b] = ids[..] else { panic!("two boxes: {ids:?}") };
            (a, b)
        };
        let volume = |h: &mut crate::scenario::Harness| {
            h.call("engine.execute", json!({"command": "inspect.measure", "params": {}}))["result"]["total"]["volume_mm3"].as_f64()
        };

        for (ha, hb, expected_index) in [("25", "0", 3), ("0", "25", 2)] {
            let mut h = crate::scenario::Harness::new();
            let (a, b) = setup_two_boxes(&mut h);
            let mut h_ungrouped = crate::scenario::Harness::new();
            let (ua, ub) = setup_two_boxes(&mut h_ungrouped);
            assert_eq!((ua, ub), (a, b));

            let before = inspect(&mut h);
            let req = json!({
                "timings": true,
                "commands": [
                    {"command": "parameters.add", "params": {"name": "extra", "expression": "15 mm"}},
                    {"command": "solid.sphere", "params": {"radius": 4, "center": [80, 0, 0], "body_name": "Extra"}},
                    {"command": "timeline.edit", "params": {"feature": a, "set": {"height": ha}}},
                    {"command": "timeline.edit", "params": {"feature": b, "set": {"height": hb}}},
                ]
            });

            let log_start = h.app.session.log.len();
            let v = batch(&mut h, req.clone());

            let q_ungrouped = super::params::parse(&req).expect("batch params");
            let Outcome::Done(v_ungrouped) = super::batch_steps(&mut h_ungrouped.app, &q_ungrouped, false) else {
                panic!("a command batch cannot be a screenshot");
            };

            // (a) Earlier steps 0..2 executed exactly once (never re-executed on grouped-run failure).
            let locale = solidcraft_ui_text::Locale::for_language(&h.app.preferences.language);
            let sphere_echo = tr!(locale, "ui.command_done", command = crate::agent_label::name_in(locale, "solid.sphere").as_str());
            let param_echo = tr!(locale, "ui.command_done", command = crate::agent_label::name_in(locale, "parameters.add").as_str());
            let log_tail = &h.app.session.log[log_start..];
            assert_eq!(log_tail.iter().filter(|l| **l == param_echo).count(), 1, "step 0 ran once: {log_tail:?}");
            assert_eq!(log_tail.iter().filter(|l| **l == sphere_echo).count(), 1, "step 1 ran once: {log_tail:?}");

            // (b) Exact failing step index, command, error message, results, and timings match ungrouped execution.
            let r = &v["result"];
            let r_un = &v_ungrouped["result"];
            assert_eq!(r["failed"]["index"], expected_index, "{v}");
            assert_eq!(r["failed"], r_un["failed"], "grouped vs ungrouped failure: {v} vs {v_ungrouped}");
            assert_eq!(r["completed"], r_un["completed"], "{v}");
            let strip_volatile = |val: &serde_json::Value| -> serde_json::Value {
                let mut cloned = val.clone();
                if let Some(arr) = cloned.as_array_mut() {
                    for item in arr {
                        if let Some(obj) = item.as_object_mut() {
                            obj.remove("ms");
                            obj.remove("recomputed");
                            obj.remove("restored");
                        }
                    }
                }
                cloned
            };
            assert_eq!(strip_volatile(&r["results"]), strip_volatile(&r_un["results"]), "{v}");
            assert_eq!(r["undone"], r_un["undone"], "{v}");
            assert_eq!(r["rolled_back"], true, "{v}");
            let timing_steps = |val: &serde_json::Value| -> Vec<(serde_json::Value, serde_json::Value)> {
                val["timings"].as_array().unwrap().iter().map(|row| (row["index"].clone(), row["command"].clone())).collect()
            };
            assert_eq!(timing_steps(r), timing_steps(r_un), "{r}");

            // (c) Full batch rollback restores state cleanly to before step 0.
            let after = inspect(&mut h);
            assert_eq!(after["undo"], before["undo"], "{after}");
            assert_eq!(after["bodies"], before["bodies"], "{after}");
            assert_eq!(without_timings(&after["timeline"]), without_timings(&before["timeline"]));
            assert!(volume(&mut h).is_some_and(|vol| (vol - 2000.0).abs() < 1e-6), "rolled back volume: {:?}", volume(&mut h));
            assert!(!h.app.session.defers_edit_refresh());
        }
    }

    /// #40374: the checkpoint a batch goes back to takes none of the 16 places: the 16 taken before a
    /// batch are all there after it, and a batch that takes 16 of its own still goes back to its
    /// start. The same in the window and on a background tab's session, and the batch's own is gone
    /// once it ends.
    #[test]
    fn a_batch_s_own_checkpoint_takes_no_place_of_the_kept_ones() {
        let run = |h: &mut crate::scenario::Harness, params: serde_json::Value, shown: bool| {
            if shown {
                return batch(h, params)["result"].clone();
            }
            let q = super::params::parse(&params).expect("batch params");
            super::batch_on(&mut h.app.session, &q, None, |session, id, params| session.execute(id, &params).map_err(|e| e.to_string()))
        };
        let boxed =
            |x: i32| json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new"}});
        for shown in [true, false] {
            let mut h = crate::scenario::Harness::new();
            let kept: Vec<u64> =
                (0..16).map(|_| h.app.run("edit.checkpoint", json!({})).expect("a checkpoint")["checkpoint"].as_u64().unwrap()).collect();
            let v = run(&mut h, json!({"commands": [boxed(0), boxed(20)]}), shown);
            assert_eq!(v["completed"], 2, "shown {shown}: {v}");
            // The batch's own had the id after the last of them.
            let own = kept.last().unwrap() + 1;
            assert!(h.app.run("edit.restore_checkpoint", json!({"checkpoint": own, "keep": true})).is_err(), "shown {shown}: its own is gone");
            for id in &kept {
                let r = h.app.run("edit.restore_checkpoint", json!({"checkpoint": id, "keep": true}));
                assert!(r.is_ok(), "shown {shown}: checkpoint {id}: {r:?}");
            }
            assert!(h.app.session.doc.features.is_empty());

            // 16 checkpoint steps, ordinary or internal.
            for params in [json!({}), json!({"internal": true})] {
                let before = h.app.session.doc.clone();
                let mut commands = vec![boxed(0)];
                commands.extend((0..16).map(|_| json!({"command": "edit.checkpoint", "params": params})));
                commands.push(json!({"command": "solid.box", "params": {"length": 0, "width": 10, "height": 10}}));
                let v = run(&mut h, json!({"commands": commands}), shown);
                assert_eq!(v["failed"]["index"], 17, "shown {shown}, {params}: {v}");
                assert_eq!(v["rolled_back"], true, "shown {shown}, {params}: {v}");
                assert!(*before == *h.app.session.doc, "shown {shown}, {params}: the design is as it was before the batch");
            }
        }
    }

    /// #28253: temporary run checkpoints are forgotten when each grouped run finishes so many
    /// grouped runs in one batch never overflow the checkpoint limit or evict outer checkpoints.
    #[test]
    fn grouped_edit_runs_do_not_leak_or_evict_checkpoints_across_many_runs() {
        let mut h = crate::scenario::Harness::new();
        let v = batch(
            &mut h,
            json!({"commands": [
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "body_name": "A"}},
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}},
            ]}),
        );
        assert!(v["result"].get("failed").is_none(), "{v}");
        let ids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
        let [a, b] = ids[..] else { panic!("two boxes: {ids:?}") };

        let outer_ckpt = h.app.run("edit.checkpoint", json!({})).expect("outer checkpoint")["checkpoint"].as_u64().unwrap();
        let before = inspect(&mut h);

        // 18 grouped edit runs (> MAX_CHECKPOINTS = 16) separated by `select.clear`, with the last run failing.
        let mut commands = Vec::new();
        for run in 0..18 {
            let ha = (run + 11).to_string();
            let hb = if run == 17 { "0".to_string() } else { (run + 12).to_string() };
            commands.push(json!({"command": "timeline.edit", "params": {"feature": a, "set": {"height": ha}}}));
            commands.push(json!({"command": "timeline.edit", "params": {"feature": b, "set": {"height": hb}}}));
            commands.push(json!({"command": "select.clear", "params": {}}));
        }
        let fail_index = commands.len() - 2;
        let v = batch(&mut h, json!({"commands": commands}));
        assert_eq!(v["result"]["failed"]["index"], fail_index, "{v}");
        assert_eq!(v["result"]["rolled_back"], true, "{v}");
        let after = inspect(&mut h);
        assert_eq!(after["bodies"], before["bodies"], "{after}");
        assert_eq!(without_timings(&after["timeline"]), without_timings(&before["timeline"]));
        // Outer checkpoint taken before the batch must still be intact (not evicted by run checkpoints).
        let restored = h.app.run("edit.restore_checkpoint", json!({"checkpoint": outer_ckpt}));
        assert!(restored.is_ok(), "outer checkpoint must not be evicted: {restored:?}");
    }

    /// #39688: the checkpoint a grouped run replays from takes no slot of the last 16 that are kept:
    /// a milestone taken before the batch is still there after it, and a batch that took 15 of its
    /// own before a refused run still goes back to its start.
    #[test]
    fn a_grouped_run_pushes_out_no_other_checkpoint() {
        let mut h = crate::scenario::Harness::new();
        let v = batch(
            &mut h,
            json!({"commands": [
                {"command": "sketch.create", "params": {"plane": "XY", "name": "First"}},
                {"command": "sketch.line", "params": {"points": [[0, 0], [40, 0], [40, 30], [0, 30]], "closed": true}},
                {"command": "sketch.finish", "params": {}},
            ]}),
        );
        assert!(v["result"].get("failed").is_none(), "{v}");
        let step = |near: [i32; 2], to: [i32; 2]| json!({"command": "sketch.move_points", "params": {"sketch": "First", "moves": [{"near": near, "to": to}]}});
        let before = h.app.session.doc.clone();
        let mut milestone = || h.app.run("edit.checkpoint", json!({})).expect("a milestone")["checkpoint"].as_u64().unwrap();
        // The batch's own checkpoint takes the last slot.
        let first = milestone();
        for _ in 1..15 {
            milestone();
        }
        let v = batch(&mut h, json!({"commands": [step([40, 30], [50, 30]), step([50, 30], [60, 30])]}));
        assert!(v["result"].get("failed").is_none(), "{v}");
        let restored = h.app.run("edit.restore_checkpoint", json!({"checkpoint": first}));
        assert!(restored.is_ok(), "the oldest milestone is still there: {restored:?}");
        assert!(*before == *h.app.session.doc);

        let mut commands = vec![step([40, 30], [50, 30])];
        commands.extend((0..15).map(|_| json!({"command": "edit.checkpoint", "params": {}})));
        commands.extend([step([50, 30], [60, 30]), step([0, 500], [1, 1])]);
        let v = batch(&mut h, json!({"commands": commands}));
        assert_eq!(v["result"]["failed"]["index"], 17, "{v}");
        assert_eq!(v["result"]["rolled_back"], true, "{v}");
        assert!(*before == *h.app.session.doc, "the design is as it was before the batch");
    }

    /// `SOLIDCRAFT_AGENT_BACKGROUND_CHECKS` is off unless set to a yes.
    #[test]
    fn agent_background_checks_are_opt_in() {
        for v in [None, Some(""), Some("0"), Some("no"), Some("off")] {
            assert!(!super::env_switch_on(v), "{v:?}");
        }
        for v in ["1", "true", "YES", " on "] {
            assert!(super::env_switch_on(Some(v)), "{v}");
        }
    }

    /// #12629: each step of `engine.script` gets what the window does after the command, as the
    /// same step of `engine.batch` gets it: the grid, the tool, the spin, a preference, the echo.
    #[test]
    fn a_script_step_gets_the_windows_follow_up_like_a_batch_step() {
        let steps = json!([
            {"command": "view.grid", "params": {"on": false}},
            {"command": "view.tool", "params": {"tool": "pan"}},
            {"command": "view.spin", "params": {"on": true}},
            {"command": "view.angle_readout", "params": {"enabled": true}},
            {"command": "sketch.create", "params": {"plane": "XY"}},
            {"command": "sketch.finish", "params": {}},
        ]);
        let window = |method: &str| {
            let mut h = crate::scenario::Harness::new();
            // No checkpoint, so the batch runs exactly the script's steps.
            let v = h.call(method, json!({"commands": steps, "rollback": false}));
            assert_eq!(v["ok"], true, "{method}: {v}");
            let app = &h.app;
            (app.ui.show_grid, app.viewport.nav, app.viewport.spin, app.preferences.show_view_angles, app.session.log.clone())
        };
        let batch = window("engine.batch");
        assert_eq!((batch.0, batch.1, batch.2, batch.3), (false, Some(crate::viewport::NavMode::Pan), true, true));
        assert_eq!(window("engine.script"), batch);
    }

    /// The first failing step stops a script, and the steps before it stay with what the window
    /// did after them: a preference set by step 1 is kept when step 3 fails.
    #[test]
    fn a_script_stops_at_its_failing_step_and_keeps_the_ones_before() {
        let mut h = crate::scenario::Harness::new();
        assert!(!h.app.preferences.show_view_angles && h.app.ui.show_grid);
        let v = h.call(
            "engine.script",
            json!({"commands": [
                {"command": "view.angle_readout", "params": {"enabled": true}},
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
                {"command": "no.such_command"},
                {"command": "view.grid", "params": {"on": false}},
            ]}),
        );
        assert_eq!(v["ok"], false, "{v}");
        assert!(v["error"].as_str().is_some_and(|e| e.starts_with("step 3 (no.such_command): ")), "{v}");
        assert!(h.app.preferences.show_view_angles, "step 1's preference stays");
        assert_eq!(inspect(&mut h)["bodies"].as_array().map(Vec::len), Some(1), "step 2's box stays");
        assert!(h.app.ui.show_grid, "nothing after the failing step ran");
        let v = h.call("engine.script", json!([{"params": {}}]));
        assert_eq!(v["error"], "script step 1: missing `command`", "{v}");
        // Parameters given as text are refused at their step, by a script and by a batch.
        let text = "{\"name\": \"Lid\"}";
        let steps = json!([{"command": "component.create", "params": text}]);
        let v = h.call("engine.script", json!({"commands": steps}));
        assert_eq!(v["error"], "step 1 (component.create): `params` must be an object", "{v}");
        let v = h.call("engine.batch", json!({"commands": steps}));
        assert_eq!(v["result"]["failed"]["error"], "`params` must be an object", "{v}");
        let v = h.call("engine.execute", json!({"command": "component.create", "params": text}));
        assert!(v["error"].as_str().is_some_and(|e| e.contains("`params` must be an object")), "{v}");
        assert!(h.app.session.doc.components.is_empty(), "nothing was created");
    }

    /// A panel command among a script's steps no longer changes how the other steps run.
    #[test]
    fn a_script_with_and_without_a_panel_step_leaves_the_window_alike() {
        let window = |panel: bool| {
            let mut app = panel_command_app();
            let mut steps = vec![
                json!({"command": "view.grid", "params": {"on": false}}),
                json!({"command": "view.tool", "params": {"tool": "pan"}}),
                json!({"command": "view.angle_readout", "params": {"enabled": true}}),
            ];
            if panel {
                steps.push(json!({"command": "layout.get"}));
            }
            let v = panel_control(&mut app, "engine.script", json!({"commands": steps}));
            assert_eq!(v["ok"], true, "{v}");
            (app.ui.show_grid, app.viewport.nav, app.preferences.show_view_angles)
        };
        assert_eq!(window(false), window(true));
        assert_eq!(window(false), (false, Some(crate::viewport::NavMode::Pan), true));
        // A failing step of such a script is named by its number, with the panel's own reason.
        let mut app = panel_command_app();
        let steps = json!([{"command": "view.grid", "params": {"on": false}}, {"command": "panel.list", "params": {"unknown": true}}]);
        let v = panel_control(&mut app, "engine.script", json!({"commands": steps}));
        assert_eq!((&v["ok"], &v["step"], &v["panel_error"]["rule"]), (&json!(false), &json!(2), &json!("schema")), "{v}");
        assert!(!app.ui.show_grid, "the step before it stays");
    }

    /// #5822: `engine.batch {coalesce_parameters}` sets a run of parameter edits together, one
    /// rebuild, and answers each step; a refused edit is named by its own step and the batch goes
    /// back. Unasked, each edit runs on its own as before.
    #[test]
    fn engine_batch_coalesces_parameter_edits_when_asked() {
        let mut h = crate::scenario::Harness::new();
        let build = json!([
            {"command": "parameters.add", "params": {"name": "w", "expression": "10 mm"}},
            {"command": "parameters.add", "params": {"name": "d", "expression": "10 mm"}},
            {"command": "solid.box", "params": {"length": "w", "width": "d", "height": 10}},
        ]);
        assert_eq!(batch(&mut h, json!({"commands": build}))["ok"], true);
        let edits = json!([
            {"command": "parameters.change", "params": {"name": "w", "expression": "20 mm"}},
            {"command": "parameters.change", "params": {"name": "d", "expression": "30 mm"}},
        ]);
        let v = batch(&mut h, json!({"commands": edits, "coalesce_parameters": true}));
        let results = v["result"]["results"].as_array().unwrap();
        assert_eq!(results.len(), 2, "{v}");
        assert!(results.iter().all(|r| r["coalesced"] == 2), "{v}");
        assert_eq!(results[1]["value"], 30.0, "{v}");
        let volume = |h: &mut crate::scenario::Harness| {
            h.call("engine.execute", json!({"command": "inspect.measure", "params": {}}))["result"]["total"]["volume_mm3"].as_f64()
        };
        assert!(volume(&mut h).is_some_and(|v| (v - 6000.0).abs() < 1e-6));
        let bad = json!([
            {"command": "parameters.change", "params": {"name": "w", "expression": "5 mm"}},
            {"command": "parameters.change", "params": {"name": "d", "expression": "1 +"}},
        ]);
        let v = batch(&mut h, json!({"commands": bad, "coalesce_parameters": true}));
        assert_eq!(v["result"]["failed"]["index"], 1, "{v}");
        assert_eq!(v["result"]["rolled_back"], true, "{v}");
        assert!(volume(&mut h).is_some_and(|v| (v - 6000.0).abs() < 1e-6), "the batch went back");
        // Unasked: one result per edit, none coalesced.
        let v = batch(&mut h, json!({"commands": edits}));
        assert!(v["result"]["results"].as_array().unwrap().iter().all(|r| r.get("coalesced").is_none()), "{v}");
    }

    /// #33320: `engine.batch {coalesce_edits: true}` coalesces a mixed run of 12
    /// `parameters.change`, `timeline.edit`, and `timeline.delete` steps into 4 evaluations (flushing
    /// at the 3 mid-run deletes plus the end), produces a result identical bit-for-bit (bodies,
    /// volumes, names, params, timeline, undo) to running without `coalesce_edits`, rebuilds
    /// immediately before a reading (`inspect.measure`), and stays off by default (`Changes a default: no`).
    #[test]
    fn engine_batch_coalesce_edits_12_mixed_changes_evaluates_once_and_matches_uncoalesced() {
        let setup = |h: &mut crate::scenario::Harness| {
            let build = json!([
                {"command": "parameters.add", "params": {"name": "p1", "expression": "10 mm"}},
                {"command": "parameters.add", "params": {"name": "p2", "expression": "12 mm"}},
                {"command": "parameters.add", "params": {"name": "p3", "expression": "14 mm"}},
                {"command": "parameters.add", "params": {"name": "p4", "expression": "16 mm"}},
                {"command": "solid.box", "params": {"length": "p1", "width": "p2", "height": "p3", "body_name": "Base"}},
                {"command": "solid.box", "params": {"length": "p4", "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B2"}},
                {"command": "solid.box", "params": {"length": 8, "width": 8, "height": 8, "corner": [80, 0, 0], "operation": "new_body", "body_name": "B3"}},
                {"command": "solid.box", "params": {"length": 6, "width": 6, "height": 6, "corner": [120, 0, 0], "operation": "new_body", "body_name": "B4"}},
                {"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [160, 0, 0], "operation": "new_body", "body_name": "D1"}},
                {"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [200, 0, 0], "operation": "new_body", "body_name": "D2"}},
                {"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [240, 0, 0], "operation": "new_body", "body_name": "D3"}},
            ]);
            let r = batch(h, json!({"commands": build}));
            assert_eq!(r["ok"], true, "{r}");
            let res = r["result"]["results"].as_array().unwrap();
            let fid = |idx: usize| res[idx]["feature"].as_u64().unwrap();
            (fid(6), fid(7), fid(8), fid(9), fid(10))
        };
        let mut h_coalesced = crate::scenario::Harness::new();
        let (b3, b4, d1, d2, d3) = setup(&mut h_coalesced);
        let mut h_plain = crate::scenario::Harness::new();
        assert_eq!(setup(&mut h_plain), (b3, b4, d1, d2, d3));

        let mixed = json!([
            {"command": "parameters.change", "params": {"name": "p1", "expression": "15 mm"}},
            {"command": "timeline.edit", "params": {"feature": b3, "set": {"height": "11"}}},
            {"command": "timeline.delete", "params": {"feature": d1}},
            {"command": "parameters.change", "params": {"name": "p2", "expression": "18 mm"}},
            {"command": "timeline.edit", "params": {"feature": b4, "set": {"length": "9"}}},
            {"command": "parameters.change", "params": {"name": "p3", "expression": "20 mm"}},
            {"command": "timeline.delete", "params": {"feature": d2}},
            {"command": "timeline.edit", "params": {"feature": b3, "set": {"width": "13"}}},
            {"command": "parameters.change", "params": {"name": "p4", "expression": "22 mm"}},
            {"command": "timeline.delete", "params": {"feature": d3}},
            {"command": "timeline.edit", "params": {"feature": b4, "set": {"height": "12"}}},
            {"command": "parameters.change", "params": {"name": "p1", "expression": "25 mm"}},
        ]);

        let evals_before = h_coalesced.app.session.evaluation_count();
        let vc = batch(&mut h_coalesced, json!({"commands": mixed, "coalesce_edits": true}));
        let coalesced_evals = h_coalesced.app.session.evaluation_count() - evals_before;
        assert_eq!(vc["ok"], true, "{vc}");
        assert_eq!(vc["result"]["completed"], 12, "{vc}");
        assert_eq!(coalesced_evals, 4, "12 mixed edits with 3 mid-run deletes must run 4 evaluations, got {coalesced_evals}");

        // Default (`coalesce_edits` omitted) stays off: 12 separate evaluations.
        let plain_before = h_plain.app.session.evaluation_count();
        let vp = batch(&mut h_plain, json!({"commands": mixed}));
        let plain_evals = h_plain.app.session.evaluation_count() - plain_before;
        assert_eq!(vp["ok"], true, "{vp}");
        assert_eq!(plain_evals, 12, "default without coalesce_edits must still evaluate 12 times");

        // Bit-for-bit equivalence: doc, undo history, measure, params, timeline.
        assert_eq!(*h_coalesced.app.session.doc, *h_plain.app.session.doc, "final documents must match");
        assert_eq!(h_coalesced.app.session.undo.len(), h_plain.app.session.undo.len(), "undo history must match");
        assert_eq!(answer(&mut h_coalesced, "inspect.measure"), answer(&mut h_plain, "inspect.measure"), "measured bodies and volumes must match");
        assert_eq!(answer(&mut h_coalesced, "parameters.list"), answer(&mut h_plain, "parameters.list"), "parameters must match");
        assert_eq!(without_timings(&inspect(&mut h_coalesced)["timeline"]), without_timings(&inspect(&mut h_plain)["timeline"]));

        // A reading (`inspect.measure`) in the middle forces a rebuild right before it so it never
        // returns stale volume, then remaining edits coalesce into 1 more evaluation (2 total).
        let with_read = json!([
            {"command": "parameters.change", "params": {"name": "p1", "expression": "30 mm"}},
            {"command": "timeline.edit", "params": {"feature": b3, "set": {"height": "14"}}},
            {"command": "inspect.measure", "params": {}},
            {"command": "parameters.change", "params": {"name": "p2", "expression": "24 mm"}},
            {"command": "timeline.edit", "params": {"feature": b4, "set": {"height": "15"}}},
        ]);
        let eb = h_coalesced.app.session.evaluation_count();
        let rc = batch(&mut h_coalesced, json!({"commands": with_read, "coalesce_edits": true}));
        assert_eq!(h_coalesced.app.session.evaluation_count() - eb, 2, "must flush before measure and once at end");
        let rp = batch(&mut h_plain, json!({"commands": with_read}));
        assert_eq!(rc["result"]["results"][2], rp["result"]["results"][2], "mid-batch measure must not be stale");
        assert_eq!(*h_coalesced.app.session.doc, *h_plain.app.session.doc);
    }

    /// #33320: a failing step in the middle of a coalesced run replays step by step so the reply
    /// names the exact failing step, same error, and leaves the exact same document state as
    /// without `coalesce_edits` — tested with both `rollback: true` and `rollback: false`.
    #[test]
    fn engine_batch_coalesce_edits_mid_failure_matches_with_and_without_rollback() {
        for rollback in [true, false] {
            let setup = |h: &mut crate::scenario::Harness| {
                let r = batch(
                    h,
                    json!({"commands": [
                        {"command": "parameters.add", "params": {"name": "w", "expression": "20 mm"}},
                        {"command": "solid.box", "params": {"length": "w", "width": 10, "height": 10, "body_name": "A"}},
                        {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}},
                        {"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "operation": "new_body", "body_name": "C"}},
                    ]}),
                );
                let res = r["result"]["results"].as_array().unwrap();
                (res[1]["feature"].as_u64().unwrap(), res[2]["feature"].as_u64().unwrap(), res[3]["feature"].as_u64().unwrap())
            };
            let mut h_c = crate::scenario::Harness::new();
            let (a, b, c) = setup(&mut h_c);
            let mut h_p = crate::scenario::Harness::new();
            assert_eq!(setup(&mut h_p), (a, b, c));

            // Step 0 succeeds, step 1 (`timeline.edit` height=0) fails on evaluation, step 2 & 3 follow.
            let steps = json!([
                {"command": "parameters.change", "params": {"name": "w", "expression": "30 mm"}},
                {"command": "timeline.edit", "params": {"feature": b, "set": {"height": "0"}}},
                {"command": "timeline.delete", "params": {"feature": c}},
                {"command": "parameters.change", "params": {"name": "w", "expression": "35 mm"}},
            ]);
            let rc = batch(&mut h_c, json!({"commands": steps, "rollback": rollback, "coalesce_edits": true}));
            let rp = batch(&mut h_p, json!({"commands": steps, "rollback": rollback}));
            assert_eq!(rc["result"]["failed"], rp["result"]["failed"], "rollback={rollback}: failed mismatch: {rc} vs {rp}");
            assert_eq!(rc["result"]["completed"], rp["result"]["completed"], "rollback={rollback}");
            assert_eq!(rc["result"]["rolled_back"], rp["result"]["rolled_back"], "rollback={rollback}");
            assert_eq!(rc["result"]["undone"], rp["result"]["undone"], "rollback={rollback}");
            assert_eq!(rc["result"]["results"].as_array().map(Vec::len), rp["result"]["results"].as_array().map(Vec::len), "rollback={rollback}");
            assert_eq!(*h_c.app.session.doc, *h_p.app.session.doc, "rollback={rollback}: final document mismatch");
            assert_eq!(h_c.app.session.undo.len(), h_p.app.session.undo.len(), "rollback={rollback}: undo mismatch");
            assert_eq!(answer(&mut h_c, "inspect.measure"), answer(&mut h_p, "inspect.measure"), "rollback={rollback}: measure mismatch");
        }
    }

    /// #33320: a `timeline.edit` with a geometric point pick (edge moved by a preceding deferred
    /// parameter change) or referencing a name created by a preceding step rebuilds as needed and
    /// produces the exact same result as without `coalesce_edits`.
    #[test]
    fn engine_batch_coalesce_edits_point_pick_and_created_name_rebuild_before_use() {
        let setup = |h: &mut crate::scenario::Harness| {
            let r = batch(
                h,
                json!({"commands": [
                    {"command": "parameters.add", "params": {"name": "len", "expression": "20 mm"}},
                    {"command": "solid.box", "params": {"length": "len", "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"}},
                    {"command": "solid.fillet", "params": {"body": "Plate", "edges": [[20, 10, 10]], "radius": 2}},
                ]}),
            );
            assert_eq!(r["ok"], true, "{r}");
            r["result"]["results"][2]["feature"].as_u64().unwrap()
        };
        let mut h_c = crate::scenario::Harness::new();
        let fillet = setup(&mut h_c);
        let mut h_p = crate::scenario::Harness::new();
        assert_eq!(setup(&mut h_p), fillet);

        // `parameters.change` stretches the plate to x=50; the next `timeline.edit` picks the
        // new edge at [50, 10, 10] by coordinates, then a new box is created and immediately edited
        // by its new name and another feature deleted.
        let steps = json!([
            {"command": "parameters.change", "params": {"name": "len", "expression": "50 mm"}},
            {"command": "timeline.edit", "params": {"feature": fillet, "set": {"edges": [[50.0, 10.0, 10.0]], "radius": "3"}}},
            {"command": "parameters.change", "params": {"name": "len", "expression": "60 mm"}},
            {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "corner": [90, 0, 0], "operation": "new_body", "name": "FreshBox", "body_name": "FreshBody"}},
            {"command": "timeline.edit", "params": {"feature": "FreshBox", "set": {"height": "15"}}},
            {"command": "parameters.change", "params": {"name": "len", "expression": "65 mm"}},
        ]);
        let rc = batch(&mut h_c, json!({"commands": steps, "coalesce_edits": true}));
        let rp = batch(&mut h_p, json!({"commands": steps}));
        assert_eq!(rc["result"]["completed"], 6, "{rc}");
        assert_eq!(rp["result"]["completed"], 6, "{rp}");
        assert_eq!(*h_c.app.session.doc, *h_p.app.session.doc);
        assert_eq!(answer(&mut h_c, "inspect.measure"), answer(&mut h_p, "inspect.measure"),);
    }

    /// #33320: `parameters.change` breaking a constrained sketch mid-run replays step by step
    /// with both `rollback: true` and `rollback: false`, naming the exact failing step and leaving
    /// the exact same document as without `coalesce_edits`. Also verifies `batch_on` (background
    /// tab path) coalesces mixed edits into 1 evaluation.
    #[test]
    fn engine_batch_coalesce_edits_sketch_failure_and_background_batch_on() {
        for rollback in [true, false] {
            let setup = |h: &mut crate::scenario::Harness| {
                let r = batch(
                    h,
                    json!({"commands": [
                        {"command": "parameters.add", "params": {"name": "a", "expression": "20 mm"}},
                        {"command": "parameters.add", "params": {"name": "b", "expression": "10 mm"}},
                        {"command": "solid.box", "params": {"length": "a", "width": 10, "height": 10, "body_name": "Base"}},
                        {"command": "sketch.create", "params": {"plane": "XY"}},
                        {"command": "sketch.circle.center", "params": {"center": [0, 0], "radius": 5}},
                        {"command": "sketch.dimension", "params": {"entities": ["c1"], "value": "b"}},
                        {"command": "sketch.finish", "params": {}},
                    ]}),
                );
                assert_eq!(r["ok"], true, "{r}");
                r["result"]["results"][2]["feature"].as_u64().unwrap()
            };
            let mut hc = crate::scenario::Harness::new();
            let base = setup(&mut hc);
            let mut hp = crate::scenario::Harness::new();
            assert_eq!(setup(&mut hp), base);

            let steps = json!([
                {"command": "parameters.change", "params": {"name": "a", "expression": "25 mm"}},
                {"command": "parameters.change", "params": {"name": "b", "expression": "-5 mm"}},
                {"command": "timeline.edit", "params": {"feature": base, "set": {"height": "12"}}},
            ]);
            let rc = batch(&mut hc, json!({"commands": steps, "rollback": rollback, "coalesce_edits": true}));
            let rp = batch(&mut hp, json!({"commands": steps, "rollback": rollback}));
            assert_eq!(rc["result"]["failed"], rp["result"]["failed"], "rollback={rollback}: {rc} vs {rp}");
            assert_eq!(rc["result"]["completed"], rp["result"]["completed"], "rollback={rollback}");
            assert_eq!(rc["result"]["rolled_back"], rp["result"]["rolled_back"], "rollback={rollback}");
            assert_eq!(*hc.app.session.doc, *hp.app.session.doc, "rollback={rollback}: doc mismatch");
        }

        // Background tab `batch_on` path also coalesces mixed edits into 1 evaluation.
        let mut s_c = solidcraft_engine::Session::default();
        let mut s_p = solidcraft_engine::Session::default();
        for s in [&mut s_c, &mut s_p] {
            s.execute("parameters.add", &json!({"name": "w", "expression": "10 mm"})).unwrap();
            s.execute("solid.box", &json!({"length": "w", "width": 10, "height": 10, "body_name": "A"})).unwrap();
            s.execute("solid.box", &json!({"length": 8, "width": 8, "height": 8, "corner": [40, 0, 0], "operation": "new_body", "body_name": "B"}))
                .unwrap();
            s.execute(
                "solid.box",
                &json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "operation": "new_body", "body_name": "Drop"}),
            )
            .unwrap();
        }
        let b_id = s_c.doc.features[1].id;
        let d_id = s_c.doc.features[2].id;
        let q_c: params::Batch = params::parse(&json!({
            "coalesce_edits": true,
            "commands": [
                {"command": "parameters.change", "params": {"name": "w", "expression": "18 mm"}},
                {"command": "timeline.edit", "params": {"feature": b_id, "set": {"height": "14"}}},
                {"command": "timeline.delete", "params": {"feature": d_id}},
                {"command": "parameters.change", "params": {"name": "w", "expression": "22 mm"}},
            ]
        }))
        .unwrap();
        let q_p: params::Batch = params::parse(&json!({"commands": q_c.commands})).unwrap();
        let eb = s_c.evaluation_count();
        let rc = batch_on(&mut s_c, &q_c, None, |s, id, p| s.execute(id, &p).map_err(|e| e.to_string()));
        assert_eq!(s_c.evaluation_count() - eb, 2, "batch_on flushes once at mid-run delete and once at end: {rc}");
        let rp = batch_on(&mut s_p, &q_p, None, |s, id, p| s.execute(id, &p).map_err(|e| e.to_string()));
        assert_eq!(rc["completed"], 4, "{rc}");
        assert_eq!(rp["completed"], 4, "{rp}");
        assert_eq!(*s_c.doc, *s_p.doc);
    }

    /// #33320 measurement benchmark (`--release --ignored --nocapture`): synthetic ~100-feature part
    /// with a 10-step mixed batch (`parameters.change`, `timeline.edit`, `timeline.delete`), 3 runs
    /// each without vs with `coalesce_edits: true`.
    #[test]
    #[ignore = "measurement"]
    fn measure_coalesce_edits_100_features_mixed_batch() {
        let build_part = || {
            let mut h = crate::scenario::Harness::new();
            let mut build = vec![
                json!({"command": "parameters.add", "params": {"name": "plate_l", "expression": "220 mm"}}),
                json!({"command": "parameters.add", "params": {"name": "plate_w", "expression": "120 mm"}}),
                json!({"command": "parameters.add", "params": {"name": "plate_h", "expression": "12 mm"}}),
                json!({"command": "parameters.add", "params": {"name": "hole_d", "expression": "4 mm"}}),
                json!({"command": "solid.box", "params": {"length": "plate_l", "width": "plate_w", "height": "plate_h", "corner": [0, 0, 0], "body_name": "Plate"}}),
            ];
            // 95 holes + 4 extra removable bosses = 100 features total (synthetic geometry).
            for row in 0..5 {
                for col in 0..19 {
                    let x = 10.0 + f64::from(col) * 10.5;
                    let y = 18.0 + f64::from(row) * 20.0;
                    build.push(json!({
                        "command": "solid.hole",
                        "params": {"position": [x, y, 0.0], "diameter": "hole_d", "depth": 10.0, "direction": [0, 0, 1]}
                    }));
                }
            }
            for k in 0..4 {
                build.push(json!({
                    "command": "solid.box",
                    "params": {"length": 6, "width": 6, "height": 20, "corner": [10.0 + f64::from(k) * 20.0, 2.0, 0.0], "operation": "join"}
                }));
            }
            let r = batch(&mut h, json!({"commands": build}));
            assert_eq!(r["ok"], true, "{r}");
            assert_eq!(h.app.session.doc.features.len(), 100, "expected 100 features");
            let fids: Vec<u64> = h.app.session.doc.features.iter().map(|f| f.id).collect();
            (h, fids)
        };

        let make_batch = |fids: &[u64], coalesce: bool| {
            let n = fids.len();
            let boss0 = fids[n - 4];
            let boss1 = fids[n - 3];
            let boss2 = fids[n - 2];
            let boss3 = fids[n - 1];
            let hole0 = fids[1];
            let hole1 = fids[2];
            json!({
                "coalesce_edits": coalesce,
                "commands": [
                    {"command": "parameters.change", "params": {"name": "plate_l", "expression": "224 mm"}},
                    {"command": "timeline.edit", "params": {"feature": boss0, "set": {"height": "22"}}},
                    {"command": "timeline.delete", "params": {"feature": boss3}},
                    {"command": "parameters.change", "params": {"name": "hole_d", "expression": "4.5 mm"}},
                    {"command": "timeline.edit", "params": {"feature": hole0, "set": {"diameter": "5"}}},
                    {"command": "parameters.change", "params": {"name": "plate_w", "expression": "124 mm"}},
                    {"command": "timeline.delete", "params": {"feature": boss2}},
                    {"command": "timeline.edit", "params": {"feature": boss1, "set": {"height": "24"}}},
                    {"command": "parameters.change", "params": {"name": "plate_h", "expression": "14 mm"}},
                    {"command": "timeline.edit", "params": {"feature": hole1, "set": {"diameter": "5.2"}}},
                ]
            })
        };

        let mut before_ms = Vec::new();
        let mut after_ms = Vec::new();
        let mut before_evals = 0usize;
        let mut after_evals = 0usize;
        for round in 0..3 {
            for &coalesce in if round % 2 == 0 { &[false, true] } else { &[true, false] } {
                let (mut h, fids) = build_part();
                let req = make_batch(&fids, coalesce);
                let e0 = h.app.session.evaluation_count();
                let t0 = std::time::Instant::now();
                let r = batch(&mut h, req);
                let dt = t0.elapsed().as_secs_f64() * 1000.0;
                let de = h.app.session.evaluation_count() - e0;
                assert_eq!(r["result"]["completed"], 10, "{r}");
                if coalesce {
                    after_ms.push(dt);
                    after_evals = de;
                } else {
                    before_ms.push(dt);
                    before_evals = de;
                }
            }
        }
        before_ms.sort_by(f64::total_cmp);
        after_ms.sort_by(f64::total_cmp);
        let med_b = before_ms[1];
        let med_a = after_ms[1];
        let p95_b = *before_ms.last().unwrap();
        let p95_a = *after_ms.last().unwrap();
        println!(
            "BENCH #33320 synthetic_100f_10steps: before(default) evals={before_evals} runs={before_ms:?} median={med_b:.1}ms p95={p95_b:.1}ms | after(coalesce_edits=true) evals={after_evals} runs={after_ms:?} median={med_a:.1}ms p95={p95_a:.1}ms | speedup={:.2}x",
            med_b / med_a
        );
    }

    /// #1833: `engine.batch` times its steps where they run, the failing one included, with the
    /// kernel's share when `profile` asks; unasked, the reply is as before.
    #[test]
    fn engine_batch_times_its_steps() {
        let mut h = crate::scenario::Harness::new();
        let steps = json!([
            {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
            {"command": "solid.box", "params": {"length": 4, "width": 4, "height": 30, "operation": "join"}},
        ]);
        let v = batch(&mut h, json!({"commands": steps, "profile": true}));
        let rows = v["result"]["timings"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 2, "{v}");
        assert_eq!(rows[1]["index"], 1);
        assert!(rows[1]["profile"]["boolean_ms"].as_f64().is_some_and(|ms| ms > 0.0), "{v}");
        assert!(v["result"]["total_ms"].as_f64().is_some(), "{v}");
        // A step that fails at its turn is timed too.
        let v = batch(&mut h, json!({"timings": true, "commands": [{"command": "solid.extrude", "params": {"distance": "bogus +"}}]}));
        assert_eq!(v["result"]["timings"].as_array().map(Vec::len), Some(1), "{v}");
        assert!(v["result"]["timings"][0].get("profile").is_none(), "{v}");
        let v = batch(&mut h, json!({"commands": [{"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}]}));
        assert!(v["result"].get("timings").is_none() && v["result"].get("total_ms").is_none(), "{v}");
    }

    #[test]
    fn engine_batch_rolls_back_at_the_first_failure() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}))["ok"], true);
        let before = inspect(&mut h);
        let v = batch(
            &mut h,
            json!({"commands": [
                {"command": "solid.sphere", "params": {"radius": 3, "center": [50, 0, 0]}},
                {"command": "solid.extrude", "params": {"distance": "bogus +"}},
                {"command": "solid.sphere", "params": {"radius": 3, "center": [80, 0, 0]}},
            ]}),
        );
        assert_eq!(v["ok"], true, "{v}");
        let r = &v["result"];
        assert_eq!((r["completed"].clone(), r["failed"]["index"].clone(), r["undone"].clone()), (json!(1), json!(1), json!(1)), "{v}");
        assert_eq!(r["failed"]["command"], "solid.extrude");
        let after = inspect(&mut h);
        assert_eq!(after["undo"], before["undo"], "{after}");
        assert_eq!(after["bodies"], before["bodies"]);
        assert_eq!(without_timings(&after["timeline"]), without_timings(&before["timeline"]));
    }

    /// #24349: a batch whose steps all go through names the features it leaves failing that did
    /// not fail before it (`failing`), so the MCP server can tell from its one request. A
    /// parameter change makes the shell's wall thicker than the box.
    #[test]
    fn engine_batch_names_the_features_it_leaves_failing() {
        let mut h = crate::scenario::Harness::new();
        let shelled = batch(
            &mut h,
            json!({"commands": [
                {"command": "parameters.add", "params": {"name": "wall", "expression": "1 mm"}},
                {"command": "solid.box", "params": {"length": 20, "width": 10, "height": 6, "corner": [0, 0, 0]}},
                {"command": "solid.shell", "params": {"faces": [[10, 5, 6]], "thickness": "wall", "name": "Hollow"}},
            ]}),
        );
        assert!(shelled["result"]["completed"] == 3 && shelled["result"].get("failing").is_none(), "{shelled}");
        let v = batch(&mut h, json!({"commands": [{"command": "parameters.change", "params": {"name": "wall", "expression": "30 mm"}}]}));
        let r = &v["result"];
        assert_eq!((&r["completed"], &r["failed"]), (&json!(1), &Value::Null), "every step went through: {v}");
        let failing = r["failing"].as_array().unwrap();
        assert_eq!(failing.len(), 1, "{v}");
        assert_eq!(
            (&failing[0]["name"], &failing[0]["type"], &failing[0]["new_feature"]),
            (&json!("Hollow"), &json!("ShellFeature"), &json!(false)),
            "{v}"
        );
        assert!(failing[0]["error"].as_str().is_some_and(|e| e.contains("too thick")), "{v}");
        // The shell already failed: a batch that leaves it so names nothing.
        let v = batch(&mut h, json!({"commands": [{"command": "solid.sphere", "params": {"radius": 2, "center": [50, 0, 0]}}]}));
        assert!(v["result"]["completed"] == 1 && v["result"].get("failing").is_none(), "{v}");
    }

    #[test]
    fn failed_batches_restore_the_form_draft_and_editor() {
        let mut h = crate::scenario::Harness::new();
        h.app.ui.show_browser = false;
        h.app.ui.show_timeline = true;
        let form = |h: &mut crate::scenario::Harness| h.call("engine.execute", json!({"command":"form.prototype.inspect"}))["result"].clone();
        let create = json!({"command":"form.prototype.create","params":{"primitive":"box","size":10,"segments":[1,1,1],"levels":1}});
        let pull = json!({"command":"form.prototype.set_vertices","params":{"vertices":[0],"positions":[[-6,-5,-5]]}});
        let finish = json!({"command":"form.prototype.commit","params":{"tolerance":0.05}});
        // A known command with parameters that are rejected at its turn.
        let fail = json!({"command":"solid.extrude","params":{"distance":"bogus +"}});
        let response = batch(&mut h, json!({"commands":[create.clone(),fail.clone()]}));
        assert_eq!(response["result"]["rolled_back"], true, "{response}");
        assert_eq!(form(&mut h)["active"], false);
        assert!(!h.app.ui.show_browser && h.app.ui.show_timeline, "a rolled-back creation must preserve the chosen panel visibility");

        assert_eq!(h.call("engine.execute", create)["ok"], true);
        let before = form(&mut h);
        for step in [pull.clone(), finish] {
            let response = batch(&mut h, json!({"commands":[step,fail.clone()]}));
            assert_eq!(response["result"]["failed"]["index"], 1, "{response}");
            assert_eq!(response["result"]["rolled_back"], true, "{response}");
            assert_eq!(form(&mut h), before);
            assert!(h.app.session.doc.features.is_empty());
            assert!(h.app.session.undo.is_empty());
            assert!(!h.app.ui.show_browser && h.app.ui.show_timeline);
        }

        let response = batch(&mut h, json!({"rollback":false,"commands":[pull,fail]}));
        assert_eq!(response["result"]["rolled_back"], false, "{response}");
        assert_ne!(form(&mut h)["points"], before["points"]);
    }

    #[test]
    fn engine_batch_without_rollback_keeps_completed_steps() {
        let mut h = crate::scenario::Harness::new();
        let v = batch(
            &mut h,
            json!({"rollback": false, "commands": [
                {"command": "solid.sphere", "params": {"radius": 3}},
                // Fails at its turn (an unknown command would be refused before the first step, #5853).
                {"command": "solid.extrude", "params": {"distance": "bogus +"}},
            ]}),
        );
        assert_eq!(v["result"]["failed"]["index"], 1, "{v}");
        assert_eq!(v["result"]["undone"], 0, "{v}");
        assert_eq!(inspect(&mut h)["bodies"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn engine_batch_step_without_a_command_fails_that_step() {
        let mut h = crate::scenario::Harness::new();
        let v = batch(&mut h, json!({"commands": [{"params": {}}]}));
        assert_eq!(v["result"]["failed"]["index"], 0, "{v}");
        assert!(v["result"]["failed"]["error"].as_str().is_some_and(|e| e.contains("missing `command`")), "{v}");
    }

    /// #5853: a step the batch would refuse at its turn (an unknown command; with strict
    /// parameter checking, a call that breaks its command's contract) refuses the batch before
    /// its first step runs, however late the step is.
    #[test]
    fn engine_batch_refuses_a_bad_step_before_the_first_runs() {
        let mut h = crate::scenario::Harness::new();
        let before = inspect(&mut h);
        let v = batch(
            &mut h,
            json!({"commands": [
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
                {"command": "solid.sphere", "params": {"radius": 3, "center": [50, 0, 0]}},
                {"command": "solid.extrud", "params": {"distance": 5}},
            ]}),
        );
        assert_eq!(v["ok"], true, "{v}");
        let r = &v["result"];
        assert_eq!((r["completed"].clone(), r["failed"]["index"].clone(), r["undone"].clone()), (json!(0), json!(2), json!(0)), "{v}");
        assert!(r["failed"]["error"].as_str().is_some_and(|e| e.starts_with("unknown command `solid.extrud`") && e.contains("solid.extrude")), "{v}");
        assert_eq!(r["not_run"], json!([0, 1, 2]), "{v}");
        let after = inspect(&mut h);
        assert_eq!((after["bodies"].clone(), after["undo"].clone()), (before["bodies"].clone(), before["undo"].clone()), "nothing ran: {after}");
        // Strict checking refuses a broken contract up front too; off, the step runs (and the
        // box command reads what it knows).
        h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Strict;
        let steps = json!([
            {"command": "solid.sphere", "params": {"radius": 3}},
            {"command": "solid.box", "params": {"lenght": 10, "width": 10, "height": 10}},
        ]);
        let v = batch(&mut h, json!({"commands": steps}));
        assert_eq!((v["result"]["completed"].clone(), v["result"]["failed"]["index"].clone()), (json!(0), json!(1)), "{v}");
        assert!(v["result"]["failed"]["error"].as_str().is_some_and(|e| e.contains("lenght")), "{v}");
        assert_eq!(inspect(&mut h)["bodies"], before["bodies"], "nothing ran");
        // `view.pick` is answered by the app, outside the command registry: not refused.
        h.app.session.param_check = solidcraft_engine::schema::ParamCheck::Off;
        let v = batch(&mut h, json!({"commands": [{"command": "view.pick", "params": {"x": 1, "y": 1}}]}));
        assert!(!v["result"]["failed"]["error"].as_str().is_some_and(|e| e.starts_with("unknown command")), "{v}");
    }

    /// A request's own `param_check` (#9184): `engine.execute`, `engine.batch` and `engine.script`
    /// run at it and say so in the reply, whatever the app's session level, which is its own again
    /// afterwards. A command that switches designs keeps the app's level.
    #[test]
    fn a_request_carries_its_own_param_check_level() {
        use solidcraft_engine::schema::ParamCheck;
        let mut h = crate::scenario::Harness::new();
        let before = inspect(&mut h);
        let warning = "unknown key `operaton`; did you mean `operation`?";
        let misspelt = |level: &str| json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "operaton": "cut"}, "param_check": level});

        let v = h.call("engine.execute", misspelt("strict"));
        assert_eq!((&v["ok"], &v["param_check"]), (&json!(false), &json!("strict")), "{v}");
        assert!(v["error"].as_str().is_some_and(|e| e.contains(warning)), "{v}");
        assert_eq!(inspect(&mut h)["bodies"], before["bodies"], "refused unrun");
        assert_eq!(h.app.session.param_check, ParamCheck::Off, "the app's own level again");

        let v = h.call("engine.execute", misspelt("warn"));
        assert_eq!((&v["ok"], &v["param_check"], &v["result"]["param_warnings"]), (&json!(true), &json!("warn"), &json!([warning])), "{v}");
        assert_eq!(h.app.session.param_check, ParamCheck::Off);

        let steps = json!([
            {"command": "solid.sphere", "params": {"radius": 3, "center": [50, 0, 0]}},
            {"command": "solid.box", "params": {"lenght": 10, "width": 10, "height": 10}},
        ]);
        let shown = inspect(&mut h)["bodies"].clone();
        let v = h.call("engine.batch", json!({"commands": steps, "param_check": "strict"}));
        assert_eq!((&v["result"]["completed"], &v["result"]["failed"]["index"], &v["param_check"]), (&json!(0), &json!(1), &json!("strict")), "{v}");
        assert_eq!(inspect(&mut h)["bodies"], shown, "nothing ran");
        let step = json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10, "operaton": "cut"}});
        let v = h.call("engine.script", json!({"commands": [step], "param_check": "warn"}));
        assert_eq!((&v["param_check"], &v["result"][0]["param_warnings"]), (&json!("warn"), &json!([warning])), "{v}");

        // Asked nothing, told nothing; a word that is no level is refused.
        let v = h.call("engine.execute", json!({"command": "inspect.measure", "params": {}}));
        assert_eq!((&v["ok"], v.get("param_check")), (&json!(true), None), "{v}");
        let v = h.call("engine.execute", json!({"command": "inspect.measure", "params": {}, "param_check": "loud"}));
        assert!(v["ok"] == false && v["error"].as_str().is_some_and(|e| e.contains("`param_check` must be off, warn or strict")), "{v}");
        // The level is this request's, not another design's.
        let v = h.call("engine.execute", json!({"command": "view.next_tab", "params": {}, "param_check": "strict"}));
        assert_eq!((&v["ok"], &v["param_check"]), (&json!(true), &json!("strict")), "{v}");
        assert_eq!(h.app.session.param_check, ParamCheck::Off);
        // Its own parameters are still checked at the request's level, before it runs.
        let v = h.call("engine.execute", json!({"command": "view.next_tab", "params": {"nonsense": 1}, "param_check": "strict"}));
        assert!(v["ok"] == false && v["error"].as_str().is_some_and(|e| e.contains("nonsense")), "{v}");
        assert_eq!(v["param_check"], "strict", "{v}");
        let v = h.call("engine.execute", json!({"command": "view.next_tab", "params": {"nonsense": 1}, "param_check": "warn"}));
        assert!(v["result"]["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{v}");
        assert_eq!(h.app.session.param_check, ParamCheck::Off);
        // Other methods ignore the field, whatever it holds.
        let v = h.call("ui.inspect", json!({"param_check": "loud"}));
        assert_eq!((&v["ok"], v.get("param_check")), (&json!(true), None), "{v}");
    }

    #[test]
    fn engine_batch_is_refused_when_a_step_loads_a_file() {
        let mut h = crate::scenario::Harness::new();
        let v = batch(
            &mut h,
            json!({"commands": [
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
                {"command": "doc.open", "params": {"path": "elsewhere.solidcraft"}},
            ]}),
        );
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["error"], "engine.batch unavailable: step 1 (doc.open) loads a file", "{v}");
        assert_eq!(inspect(&mut h)["bodies"].as_array().map(Vec::len), Some(0), "nothing may run before the refusal");
        let v = batch(&mut h, json!({"commands": [{"command": "pointcloud.reload", "params": {"cloud": 1}}]}));
        assert_eq!(v["error"], "engine.batch unavailable: step 0 (pointcloud.reload) loads a file", "{v}");
        // In any spelling the engine takes.
        let v = batch(&mut h, json!({"commands": [{"command": "POINTCLOUD.RELOAD", "params": {"cloud": 1}}]}));
        assert_eq!(v["error"], "engine.batch unavailable: step 0 (pointcloud.reload) loads a file", "{v}");
    }

    #[test]
    fn engine_batch_runs_while_the_agent_cursor_is_shown() {
        let mut h = crate::scenario::Harness::new();
        assert_eq!(h.call("ui.agent_cursor", json!({"show": true}))["ok"], true);
        let v = batch(&mut h, json!({"commands": [{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}]}));
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["result"]["completed"], 1, "{v}");
        assert_eq!(inspect(&mut h)["bodies"].as_array().map(Vec::len), Some(1));
    }

    /// A failed batch says whether the design really went back (`rolled_back`), not just whether
    /// it was asked to.
    #[test]
    fn engine_batch_reports_whether_it_rolled_back() {
        let mut h = crate::scenario::Harness::new();
        let steps = json!([{"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}, {"command": "solid.extrude", "params": {"distance": "bogus +"}}]);
        let v = batch(&mut h, json!({"commands": steps.clone()}));
        assert_eq!((&v["result"]["rolled_back"], &v["result"]["undone"]), (&json!(true), &json!(1)), "{v}");
        let v = batch(&mut h, json!({"commands": steps, "rollback": false}));
        assert_eq!((&v["result"]["rolled_back"], &v["result"]["undone"]), (&json!(false), &json!(0)), "{v}");
        assert_eq!(inspect(&mut h)["bodies"].as_array().map(Vec::len), Some(1));
        // Refused before its first step (#10749): nothing ran, so the design is where the batch
        // started, which `rolled_back` says as it does after a rollback that went back.
        let refused = json!([{"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5}}, {"command": "solid.boxx", "params": {}}]);
        let v = batch(&mut h, json!({"commands": refused.clone()}));
        assert_eq!((&v["result"]["completed"], &v["result"]["not_run"]), (&json!(0), &json!([0, 1])), "{v}");
        assert_eq!((&v["result"]["rolled_back"], &v["result"]["undone"]), (&json!(true), &json!(0)), "{v}");
        let v = batch(&mut h, json!({"commands": refused, "rollback": false}));
        assert_eq!(v["result"]["rolled_back"], json!(false), "{v}");
        assert_eq!(inspect(&mut h)["bodies"].as_array().map(Vec::len), Some(1), "nothing ran");
    }

    /// Every step of a batch from an MCP server stays inside the agent's folders (#205), as an
    /// `engine.execute` would.
    #[test]
    fn engine_batch_stays_inside_allow_paths() {
        let mut h = crate::scenario::Harness::new();
        let base = vfs::temp_dir().join(format!("solidcraft-batch-scope-{}", std::process::id()));
        let (root, out) = (base.join("root"), base.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let export = |d: &std::path::Path| json!({"command": "file.export", "params": {"path": d.join("a.step").to_string_lossy()}});
        let v = batch(
            &mut h,
            json!({"allow_paths": [root.to_string_lossy()], "commands": [
                {"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}},
                export(&root),
                export(&out),
            ]}),
        );
        assert_eq!(v["result"]["failed"]["index"], 2, "{v}");
        assert!(v["result"]["failed"]["error"].as_str().is_some_and(|e| e.contains("outside the folders this agent may use")), "{v}");
        assert!(root.join("a.step").exists());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing written outside");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// An MCP server's `doc.open` and imports load off the window thread (`file_load`), where
    /// the agent's folders hold as they do for every other request.
    #[test]
    fn file_loads_stay_inside_allow_paths() {
        let mut h = crate::scenario::Harness::new();
        let base = vfs::temp_dir().join(format!("solidcraft-load-scope-{}", std::process::id()));
        let (root, out) = (base.join("root"), base.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        for d in [&root, &out] {
            std::fs::write(d.join("part.solidcraft"), solidcraft_engine::io::write_design(&s.doc).unwrap()).unwrap();
        }
        s.execute("file.export", &json!({"path": out.join("part.step").to_string_lossy()})).unwrap();
        let load = |command: &str, d: &std::path::Path, file: &str| json!({"command": command, "params": {"path": d.join(file).to_string_lossy()}, "allow_paths": [root.to_string_lossy()]});
        for (command, file) in [("doc.open", "part.solidcraft"), ("file.insert_step", "part.step")] {
            let (v, _) = h.call_queued("engine.execute", load(command, &out, file));
            assert!(v["ok"] == false && v.to_string().contains("outside the folders this agent may use"), "{command}: {v}");
        }
        let (v, _) = h.call_queued("engine.execute", load("doc.open", &root, "part.solidcraft"));
        assert_eq!(v["ok"], true, "{v}");
        let (v, _) = h.call_queued("engine.execute", json!({"command": "doc.open", "params": {"path": "x"}, "allow_paths": "/"}));
        assert!(v["error"].as_str().is_some_and(|e| e.contains("allow_paths")), "{v}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Each step runs as `engine.execute` runs it: same results, same design.
    #[test]
    fn engine_batch_matches_engine_execute() {
        let steps = [
            json!({"command": "sketch.create", "params": {"plane": "XY"}}),
            json!({"command": "sketch.rectangle.two_point", "params": {"p0": [0, 0], "p1": [40, 30]}}),
            json!({"command": "sketch.finish", "params": {}}),
            json!({"command": "solid.extrude", "params": {"distance": 20}}),
        ];
        let mut a = crate::scenario::Harness::new();
        let batched = batch(&mut a, json!({"commands": steps}));
        let mut b = crate::scenario::Harness::new();
        let one_by_one: Vec<_> = steps.iter().map(|s| b.call("engine.execute", s.clone())["result"].clone()).collect();
        assert_eq!(without_timings(&batched["result"]["results"]), without_timings(&json!(one_by_one)), "{batched}");
        assert_eq!(without_timings(&inspect(&mut a)["timeline"]), without_timings(&inspect(&mut b)["timeline"]));
        assert_eq!(a.app.cam, b.app.cam, "the first-body fit must happen as for engine.execute");
    }

    #[test]
    fn existing_single_body_control_queries_keep_the_current_camera_and_history() {
        let mut saved = solidcraft_engine_app::session();
        saved.execute("solid.box", &json!({"length":80,"width":50,"height":12,"body_name":"Subject"})).unwrap();
        let mut h = crate::scenario::Harness::new();
        crate::documents::open_tab(&mut h.app, Session::opened((*saved.doc).clone(), None)).unwrap();
        h.call("ui.resize", json!({"width":1440,"height":1000}));
        h.frames(4);
        crate::render_workspace::enter(&mut h.app, true).unwrap();
        h.frames(4);
        h.app.cancel_view_animation();
        h.app.cam.distance = 321.0;
        h.app.cam.yaw = 0.3;
        let camera = h.app.cam;
        let document = h.app.session.doc.clone();
        let history = (h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len());
        assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
        assert_eq!(h.app.session.undo.len(), 0, "a freshly opened one-body design exercises the old refit heuristic");
        for command in ["appearance.library", "render.settings.get", "render.scene"] {
            let reply = h.call("engine.execute", json!({"command":command,"params":{}}));
            assert_eq!(reply["ok"], true, "{command}: {reply}");
            h.frames(4);
            assert_eq!(h.app.cam, camera, "read-only {command} must keep the product framing");
            assert!(h.app.pending_fit.is_none());
            assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
            assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
        }
        let reply = h.call(
            "engine.batch",
            json!({"commands":[
                {"command":"appearance.library","params":{}}, {"command":"render.scene","params":{}}
            ]}),
        );
        assert_eq!(reply["ok"], true, "{reply}");
        h.frames(4);
        assert_eq!(h.app.cam, camera);
        assert!(std::sync::Arc::ptr_eq(&document, &h.app.session.doc));
        assert_eq!((h.app.session.revision, h.app.session.undo.len(), h.app.session.redo.len()), history);
    }

    #[test]
    fn control_undo_from_three_steps_to_two_still_fits_the_first_body() {
        for id in ["edit.undo", "EDIT.UNDO"] {
            let mut h = crate::scenario::Harness::new();
            h.frames(4);
            h.app.run("solid.box", json!({"length":80,"width":50,"height":12,"body_name":"Subject"})).unwrap();
            h.app.run("appearance.assign", json!({"bodies":["Subject"],"color":"#204080"})).unwrap();
            let feature = h.app.session.doc.features[0].id;
            h.app.run("timeline.delete", json!({"feature":feature})).unwrap();
            assert_eq!(h.app.session.undo.len(), 3);
            assert!(h.app.session.world_state().unwrap().bodies.is_empty());
            h.app.cancel_view_animation();
            h.app.cam.distance = 10_000.0;
            assert!(h.app.pending_fit.is_none());
            let r = super::execute(&mut h.app, id, json!({}));
            assert!(r.is_ok(), "{r:?}");
            assert_eq!(h.app.session.undo.len(), 2);
            assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
            assert!(h.app.pending_fit.is_some(), "Undo crossing the early-history boundary must retain the measured first-body fit");
            h.frames(4);
            assert!(h.app.pending_fit.is_none());
            assert!(h.app.cam.distance < 1000.0);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn control_finish_edit_from_a_long_empty_part_still_fits_the_returned_assembly() {
        for id in ["component.finish_edit", "COMPONENT.FINISH_EDIT"] {
            let mut h = crate::scenario::Harness::new();
            h.frames(4);
            let part_path = h.dir.join("part.sc");
            let assembly_path = h.dir.join("assembly.sc");
            let mut part = solidcraft_engine_app::session();
            part.execute("solid.box", &json!({"length":80,"width":50,"height":12,"body_name":"Subject"})).unwrap();
            part.execute("file.save", &json!({"path":part_path})).unwrap();
            let component = h.app.run("component.insert_design", json!({"path":part_path})).unwrap()["component"].as_u64().unwrap();
            h.app.run("file.save", json!({"path":assembly_path})).unwrap();
            h.settle();
            h.app.cancel_view_animation();
            h.app.cam.distance = 10_000.0;
            let assembly_camera = h.app.cam;
            let assembly = h.app.session.doc.clone();
            let assembly_history = (h.app.session.undo.len(), h.app.session.redo.len());
            assert_eq!(assembly_history, (1, 0));
            assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);

            h.app.run("component.edit_in_place", json!({"component":component})).unwrap();
            h.settle();
            assert!(h.app.edit_in_place.active.is_some());
            assert_eq!(h.app.session.path.as_deref(), part_path.to_str());
            assert!(h.app.session.undo.is_empty());
            h.app.run("appearance.assign", json!({"bodies":["Subject"],"color":"#204080"})).unwrap();
            h.app.run("parameters.add", json!({"name":"clearance","expression":"1 mm"})).unwrap();
            let feature = h.app.session.doc.features[0].id;
            h.app.run("timeline.delete", json!({"feature":feature})).unwrap();
            h.app.run("file.save", json!({})).unwrap();
            assert_eq!(h.app.session.undo.len(), 3);
            assert!(!h.app.session.is_dirty());
            assert!(h.app.session.world_state().unwrap().bodies.is_empty());
            assert!(h.app.pending_fit.is_none());

            // Finish switches synchronously to the assembly's own saved history and
            // last loaded one-body model, before any background link refresh lands.
            let r = super::execute(&mut h.app, id, json!({}));
            assert!(r.is_ok(), "{id}: {r:?}");
            assert!(h.app.edit_in_place.active.is_none());
            assert_eq!(h.app.session.path.as_deref(), assembly_path.to_str());
            assert!(std::sync::Arc::ptr_eq(&assembly, &h.app.session.doc));
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), assembly_history);
            assert_eq!(h.app.session.world_state().unwrap().bodies.len(), 1);
            assert_eq!(
                (h.app.cam.yaw, h.app.cam.pitch, h.app.cam.roll, h.app.cam.fov, h.app.cam.up),
                (assembly_camera.yaw, assembly_camera.pitch, assembly_camera.roll, assembly_camera.fov, assembly_camera.up),
                "returning to the tab restores its orientation and projection while fitting its body"
            );
            assert!(h.app.pending_fit.is_some(), "{id}: a session swap must retain the measured first-body fit");
            h.settle();
            assert!(h.app.pending_fit.is_none());
            assert!(h.app.cam.distance < 1000.0);
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), assembly_history);
        }
    }

    #[test]
    fn control_first_body_creation_still_fits_but_later_appearance_edits_do_not() {
        let mut h = crate::scenario::Harness::new();
        h.frames(4);
        h.app.cancel_view_animation();
        h.app.cam.distance = 10_000.0;
        let (request, _receiver) =
            ControlRequest::new("engine.execute", json!({"command":"solid.box","params":{"length":80,"width":50,"height":12,"body_name":"Subject"}}));
        let Outcome::Done(reply) = handle(&mut h.app, &h.ctx, &request) else { panic!("a command reply cannot be a screenshot") };
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(h.app.pending_fit.is_some(), "the first actual body must request the measured fit");
        h.frames(4);
        assert!(h.app.pending_fit.is_none());
        assert!(h.app.cam.distance < 1000.0);
        h.app.cam.yaw = 0.7;
        h.app.cam.distance = 321.0;
        let camera = h.app.cam;
        let undo = h.app.session.undo.len();
        let reply = h.call("engine.execute", json!({"command":"appearance.assign","params":{"bodies":["Subject"],"color":"#204080"}}));
        assert_eq!(reply["ok"], true, "{reply}");
        h.frames(4);
        assert_eq!(h.app.cam, camera);
        assert!(h.app.pending_fit.is_none());
        assert_eq!(h.app.session.undo.len(), undo + 1);
    }

    /// A request carrying `allow_paths` (from an MCP server, #205) reaches files only inside
    /// those folders; the same request without it, like the user's own dialogs, is unconfined.
    #[test]
    fn requests_with_allow_paths_stay_inside_them() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let base = vfs::temp_dir().join(format!("solidcraft-control-scope-{}", std::process::id()));
        let (root, out) = (base.join("root"), base.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let at = |d: &std::path::Path, f: &str| d.join(f).to_string_lossy().to_string();
        let mut call = |method: &str, mut params: Value, scoped: bool| {
            if scoped {
                params["allow_paths"] = json!([root.to_string_lossy()]);
            }
            let (req, _rx) = ControlRequest::new(method, params);
            match handle(&mut app, &crate::fonts::test_context(), &req) {
                Outcome::Done(v) => v,
                Outcome::Screenshot { path } => json!({"ok": true, "screenshot": path}),
                Outcome::Deferred => Value::Null,
            }
        };
        let export = |p: String| json!({"command": "file.export", "params": {"path": p}});
        assert_eq!(call("engine.execute", export(at(&root, "a.step")), true)["ok"], true);
        if crate::gpu::test_picture_renderer() {
            assert_eq!(call("ui.render", json!({"path": at(&root, "a.png"), "width": 32, "height": 32}), true)["ok"], true);
        }
        assert_eq!(call("ui.screenshot", json!({"path": at(&root, "b.png")}), true)["ok"], true);
        // Settings profiles are read and written by the app, not the engine, and stay inside too (#11362).
        let profile = |id: &str, params: Value| json!({"command": id, "params": params});
        let poc = json!({"format": "solidcraft-profile/1", "name": "scope-poc"});
        assert_eq!(call("engine.execute", profile("settings.profile.import", json!({"profile": poc})), true)["ok"], true);
        let inside = json!({"name": "scope-poc", "path": at(&root, "p.json")});
        assert_eq!(call("engine.execute", profile("settings.profile.export", inside), true)["ok"], true);
        assert_eq!(call("engine.execute", profile("settings.profile.import", json!({"path": at(&root, "p.json")})), true)["ok"], true);
        std::fs::write(at(&base, "p.json"), poc.to_string()).unwrap();
        for (method, params) in [
            ("engine.execute", export(at(&out, "a.step"))),
            ("engine.execute", export(at(&root, "../out/a.step"))),
            ("engine.script", json!({"commands": [{"command": "file.export", "params": {"path": at(&out, "a.step")}}]})),
            ("ui.render", json!({"path": at(&out, "a.png"), "width": 32, "height": 32})),
            ("ui.screenshot", json!({"path": at(&out, "b.png")})),
            ("engine.execute", profile("settings.profile.export", json!({"name": "scope-poc", "path": at(&out, "p.json")}))),
            ("engine.execute", profile("settings.profile.import", json!({"path": at(&base, "p.json")}))),
            ("engine.execute", profile("settings.profile.import", json!({"path": at(&out, "missing.json")}))),
        ] {
            let v = call(method, params, true);
            assert!(v["ok"] == false && v.to_string().contains("outside the folders this agent may use"), "{method}: {v}");
        }
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing written outside");
        assert_eq!(call("engine.execute", export(at(&out, "a.step")), false)["ok"], true, "without allow_paths: unconfined");
        let bad = call("engine.execute", json!({"command": "file.new", "allow_paths": "/"}), false);
        assert!(bad["error"].as_str().is_some_and(|e| e.contains("allow_paths")), "{bad}");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The picture of `ui.screenshot` is written frames after the request was judged, so the request's
    /// folders are kept for it, and the file is judged by them again where it is written. One that has
    /// come to lie outside them by then is refused, and nothing is written there.
    #[test]
    fn a_screenshot_is_judged_again_where_it_is_written() {
        let root = std::env::temp_dir().join(format!("solidcraft-late-shot-{}", std::process::id()));
        let (given, outside) = (root.join("given"), root.join("outside"));
        for folder in [&given, &outside] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let at = |folder: &std::path::Path| folder.join("a.png").to_string_lossy().to_string();
        let (mut app, ctx) = (SolveApp::new(Session::default(), Services::default()), crate::fonts::test_context());
        let (request, _reply) = ControlRequest::new("ui.screenshot", json!({"path": at(&given), "allow_paths": [given.to_string_lossy()]}));
        app.run_control(&ctx, request);
        let token = app.shots.pending.first().expect("the request waits for its frame").0;
        let image = egui::ColorImage::filled([4, 3], egui::Color32::RED);
        let save = |app: &SolveApp, path: &str| save_requested_screenshot(&app.shot_scopes, token, &image, Some(path));
        let refused = save(&app, &at(&outside));
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(!outside.join("a.png").exists());
        assert_eq!(save(&app, &at(&given))["ok"], true);
        assert!(given.join("a.png").exists());
        // Once it is answered, nothing of it is kept.
        app.shots.pending.clear();
        app.collect_screenshots(&ctx);
        assert!(app.shot_scopes.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Folders that can't be told are an error and not "no limit", so a picture asked for with them
    /// is never taken (#42449 review).
    #[test]
    fn a_screenshot_without_folders_to_hold_it_to_is_refused() {
        let root = std::env::temp_dir().join(format!("solidcraft-shot-folders-{}", std::process::id()));
        let (given, outside) = (root.join("given"), root.join("outside"));
        for folder in [&given, &outside] {
            std::fs::create_dir_all(folder).unwrap();
        }
        let ask = |params: Value| ControlRequest::new("ui.screenshot", params).0;
        let path = given.join("a.png").to_string_lossy().to_string();
        let folders = json!([given.to_string_lossy()]);
        let mut session = Session::default();
        let confined = ask(json!({"path": path, "allow_paths": folders}));
        assert!(matches!(screenshot_scopes(&session, &confined, true), Ok((Some(_), Some(_)))));
        assert!(matches!(screenshot_scopes(&session, &confined, false), Ok((Some(_), None))));
        assert!(matches!(screenshot_scopes(&session, &ask(json!({"path": path})), true), Ok((None, None))));
        assert!(screenshot_scopes(&session, &ask(json!({"path": path, "allow_paths": "/"})), true).is_err());
        // The design came to lie outside the caller's folders.
        session.path = Some(outside.join("a.sc").to_string_lossy().to_string());
        assert_eq!(screenshot_scopes(&session, &confined, true).unwrap_err(), OUTSIDE_ACTIVE_DESIGN_ERR);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A screenshot is written through `vfs`, as other saves are, so the web app can hand it out
    /// as a download (#7192). On the disk it is the same PNG with the same reply. A folder scope
    /// active while it is written refuses a path outside it, which shows the write goes through
    /// `vfs`. (`ui.screenshot` checks an agent's folders when the request arrives, and
    /// [`save_requested_screenshot`] again in the later frame that writes it.)
    #[test]
    fn screenshots_are_written_through_vfs_with_the_same_reply() {
        let base = vfs::temp_dir().join(format!("solidcraft-shot-scope-{}", std::process::id()));
        let (root, out) = (base.join("root"), base.join("out"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let image = egui::ColorImage::new([4, 3], vec![egui::Color32::GREEN; 12]);
        let path = root.join("shot.png").to_string_lossy().to_string();
        assert_eq!(save_screenshot(&image, Some(&path)), json!({"ok": true, "result": {"path": path, "width": 4, "height": 3}}));
        let png = image::load_from_memory_with_format(&std::fs::read(&path).unwrap(), image::ImageFormat::Png).unwrap().into_rgba8();
        assert_eq!((png.dimensions(), png.get_pixel(0, 0).0), ((4, 3), [0, 255, 0, 255]));
        let outside = out.join("shot.png").to_string_lossy().to_string();
        let v = vfs::scoped(Some(vfs::PathScope::new([root.clone()])), || save_screenshot(&image, Some(&outside)));
        assert!(v["ok"] == false && v["error"].as_str().is_some_and(|e| e.contains("outside the folders this agent may use")), "{v}");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing written outside");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A model render is written through `vfs` too, so the web app stores it or hands it out as a
    /// download instead of failing in `std::fs` (#34697). A folder the scope may only read takes
    /// no render, which shows the write goes through `vfs::write`, not a read check and std.
    #[test]
    fn model_renders_are_written_through_vfs() {
        if !crate::gpu::test_picture_renderer() {
            return;
        }
        let base = vfs::temp_dir().join(format!("solidcraft-render-vfs-{}", std::process::id()));
        let (root, read_only) = (base.join("root"), base.join("read-only"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&read_only).unwrap();
        let scope = || Some(vfs::PathScope::new([root.clone(), read_only.clone()]).with_read_only([read_only.clone()]));
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let mut call = |path: &std::path::Path| {
            let (req, _rx) = ControlRequest::new("ui.render", json!({"path": path.to_string_lossy(), "width": 32, "height": 32}));
            vfs::scoped(scope(), || match handle(&mut app, &crate::fonts::test_context(), &req) {
                Outcome::Done(v) => v,
                Outcome::Screenshot { .. } | Outcome::Deferred => panic!("ui.render took a screenshot"),
            })
        };
        let inside = root.join("render.png");
        assert_eq!(call(&inside)["ok"], true);
        assert!(image::load_from_memory_with_format(&std::fs::read(&inside).unwrap(), image::ImageFormat::Png).is_ok());
        let v = call(&read_only.join("render.png"));
        assert_eq!(v["ok"], false, "a folder the scope may only read takes no render: {v}");
        assert_eq!(std::fs::read_dir(&read_only).unwrap().count(), 0, "nothing written in the read-only folder");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_model_render_never_takes_a_designs_place() {
        let dir = std::env::temp_dir().join(format!("solidcraft-render-design-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let json_design = dir.join("saved.json");
        s.execute("file.save_as", &json!({"path": json_design.to_str().unwrap(), "format": "json"})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let named = dir.join("part.sc");
        std::fs::write(&named, b"the design").unwrap();
        for design in [named, json_design] {
            let before = std::fs::read(&design).unwrap();
            let (req, _rx) = ControlRequest::new("ui.render", json!({"path": design.to_string_lossy(), "width": 32, "height": 32}));
            let Outcome::Done(v) = handle(&mut app, &crate::fonts::test_context(), &req) else { panic!("ui.render took a screenshot") };
            assert!(v["ok"] == false && v["error"].as_str().is_some_and(|e| e.contains("would replace it")), "{v}");
            assert_eq!(std::fs::read(&design).unwrap(), before);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without a `path`, a screenshot goes to `vfs::temp_dir`: in the web app a folder kept in
    /// memory, where std's temporary folder panics (#7192).
    #[test]
    fn a_screenshot_without_a_path_goes_to_the_vfs_temporary_folder() {
        let image = egui::ColorImage::new([4, 3], vec![egui::Color32::GREEN; 12]);
        let path = vfs::temp_dir().join("solidcraft-shot.png");
        let reply = save_screenshot(&image, None);
        assert_eq!(reply, json!({"ok": true, "result": {"path": path.to_string_lossy(), "width": 4, "height": 3}}));
        assert!(path.is_file());
    }

    /// A request's `design_folders` (where its MCP agent opened or saved a design, #7181) count
    /// as the open design's folder does: their files are reachable, their hidden files and the
    /// folders beside them are not, and a list that is not one of at most
    /// `vfs::MAX_DESIGN_FOLDERS` folders is refused.
    #[test]
    fn a_requests_design_folders_count_as_the_open_designs() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let mut app = SolveApp::new(s, Services::default());
        let base = vfs::temp_dir().join(format!("solidcraft-control-design-folders-{}", std::process::id()));
        let (root, proj, out) = (base.join("root"), base.join("proj"), base.join("out"));
        for d in [&root, &proj.join(".git"), &out] {
            std::fs::create_dir_all(d).unwrap();
        }
        let at = |d: &std::path::Path, f: &str| d.join(f).to_string_lossy().to_string();
        let mut call = |path: String, designs: Value| {
            let params =
                json!({"command": "file.export", "params": {"path": path}, "allow_paths": [root.to_string_lossy()], "design_folders": designs});
            let (req, _rx) = ControlRequest::new("engine.execute", params);
            match handle(&mut app, &crate::fonts::test_context(), &req) {
                Outcome::Done(v) => v,
                Outcome::Screenshot { path } => json!({"ok": true, "screenshot": path}),
                Outcome::Deferred => Value::Null,
            }
        };
        let designs = json!([proj.to_string_lossy()]);
        assert_eq!(call(at(&proj, "a.step"), designs.clone())["ok"], true);
        for p in [at(&proj, ".secret.step"), at(&proj, ".git/a.step"), at(&out, "a.step")] {
            let v = call(p.clone(), designs.clone());
            assert!(v["ok"] == false && v.to_string().contains("outside the folders this agent may use"), "{p}: {v}");
        }
        assert!(!proj.join(".secret.step").exists() && !proj.join(".git/a.step").exists());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "nothing written beside it");
        let too_many = json!(vec![proj.to_string_lossy(); vfs::MAX_DESIGN_FOLDERS + 1]);
        for bad in [json!(proj.to_string_lossy()), json!([1]), too_many] {
            let v = call(at(&proj, "b.step"), bad);
            assert!(v["error"].as_str().is_some_and(|e| e.contains("design_folders")), "{v}");
        }
        assert!(!proj.join("b.step").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// #26031: when two bridged callers have separate `allow_paths` (`dirA` and `dirB`) and
    /// session B saves `dirB/b.sc` as the active design, session A's commands against the active
    /// design are refused without leaking B's path, while `document.list`, `document.activate`,
    /// and `new_tab: true` still let session A work on a design inside its own folders.
    #[test]
    fn scoped_caller_cannot_edit_or_read_active_design_outside_its_folders() {
        let mut app = SolveApp::new(Session::default(), Services::default());
        let ctx = crate::fonts::test_context();
        let base = vfs::temp_dir().join(format!("solidcraft-control-two-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (dir_a, dir_b) = (base.join("dirA"), base.join("dirB"));
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let file_a = dir_a.join("a.sc").to_string_lossy().to_string();
        let file_b = dir_b.join("b.sc").to_string_lossy().to_string();

        let call_as = |app: &mut SolveApp, allow: &std::path::Path, method: &str, mut params: Value| {
            params["allow_paths"] = json!([allow.to_string_lossy()]);
            let (req, _rx) = ControlRequest::new(method, params);
            match handle(app, &ctx, &req) {
                Outcome::Done(v) => v,
                Outcome::Screenshot { path } => json!({"ok": true, "screenshot": path}),
                Outcome::Deferred => Value::Null,
            }
        };

        // Session A creates and saves `dirA/a.sc` in tab 0.
        assert_eq!(
            call_as(&mut app, &dir_a, "engine.execute", json!({"command": "solid.box", "params": {"length": 10, "width": 10, "height": 10}}))["ok"],
            true
        );
        assert_eq!(call_as(&mut app, &dir_a, "engine.execute", json!({"command": "file.save_as", "params": {"path": file_a}}))["ok"], true);
        let id_a = app.session.document_id.clone();

        // Session B opens a new tab and saves `dirB/b.sc`, making B's design active.
        assert_eq!(call_as(&mut app, &dir_b, "engine.execute", json!({"command": "file.new", "params": {"new_tab": true}}))["ok"], true);
        assert_eq!(
            call_as(&mut app, &dir_b, "engine.execute", json!({"command": "solid.box", "params": {"length": 5, "width": 5, "height": 5}}))["ok"],
            true
        );
        assert_eq!(call_as(&mut app, &dir_b, "engine.execute", json!({"command": "file.save_as", "params": {"path": file_b}}))["ok"], true);
        let id_b = app.session.document_id.clone();

        // Session A's commands targeting the active design (`dirB/b.sc`) are refused and never leak its path.
        for (method, params) in [
            ("engine.execute", json!({"command": "parameters.add", "params": {"name": "p1", "expression": "3 mm"}})),
            ("engine.execute", json!({"command": "file.export", "params": {"path": dir_b.join("leak.step").to_string_lossy()}})),
            ("engine.execute", json!({"command": "file.new", "params": {}})),
            ("engine.execute", json!({"command": "doc.open", "params": {"path": file_a}})),
            ("engine.execute", json!({"command": "document.close", "params": {}})),
            ("engine.batch", json!({"commands": [{"command": "parameters.add", "params": {"name": "p2", "expression": "4 mm"}}]})),
            ("engine.script", json!({"commands": [{"command": "parameters.add", "params": {"name": "p3", "expression": "5 mm"}}]})),
            ("document.inspect", json!({})),
            ("document.selection", json!({})),
            ("document.close", json!({})),
            ("ui.render", json!({"path": dir_a.join("shot.png").to_string_lossy(), "width": 32, "height": 32})),
            ("ui.screenshot", json!({"path": dir_a.join("shot.png").to_string_lossy()})),
        ] {
            let reply = call_as(&mut app, &dir_a, method, params);
            let err_text = reply["error"].as_str().unwrap_or("");
            assert_eq!(reply["ok"], false, "{method} should be refused: {reply}");
            assert!(err_text.contains("outside the folders this caller may use"), "{method}: {reply}");
            assert!(!err_text.contains("dirB") && !err_text.contains("b.sc"), "error must not leak hidden path: {reply}");
        }
        assert!(!dir_b.join("leak.step").exists());

        // Session B's design was not modified by session A.
        let b_params = call_as(&mut app, &dir_b, "engine.execute", json!({"command": "parameters.list", "params": {}}));
        assert_eq!(b_params["ok"], true, "{b_params}");
        let b_names: Vec<&str> = b_params["result"]["parameters"].as_array().unwrap().iter().filter_map(|p| p["name"].as_str()).collect();
        assert!(!b_names.iter().any(|n| matches!(*n, "p1" | "p2" | "p3")), "session A parameters must not land in B: {b_names:?}");

        // Session A can still list tabs (with B's path hidden), cannot activate B's tab, and can
        // switch back to its own tab (`dirA/a.sc`) or open a new tab.
        let listed = call_as(&mut app, &dir_a, "engine.execute", json!({"command": "document.list", "params": {}}));
        assert_eq!(listed["ok"], true, "{listed}");
        let docs = listed["result"]["documents"].as_array().unwrap();
        let row_a = docs.iter().find(|d| d["document_id"] == id_a).unwrap();
        let row_b = docs.iter().find(|d| d["document_id"] == id_b).unwrap();
        assert_eq!(row_a["path"], json!(file_a));
        assert!(row_b["path"].is_null(), "outside active design path must stay hidden: {listed}");

        let act_b = call_as(&mut app, &dir_a, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_b}}));
        assert_eq!(act_b["ok"], false, "activating B must stay refused: {act_b}");

        let act_a = call_as(&mut app, &dir_a, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_a}}));
        assert_eq!(act_a["ok"], true, "activating A must succeed: {act_a}");
        let add_a = call_as(&mut app, &dir_a, "engine.execute", json!({"command": "parameters.add", "params": {"name": "p1", "expression": "3 mm"}}));
        assert_eq!(add_a["ok"], true, "editing A after activating it must succeed: {add_a}");

        // Switch back to B: an unconfined bridge (`allow_open_design: true`, i.e. `--connect` with
        // no `--allow-path`) and an in-app assistant turn (`chat_turn`) still work on B, while a
        // non-boolean `allow_open_design` is refused.
        assert_eq!(call_as(&mut app, &dir_b, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_b}}))["ok"], true);
        let (bad_flag_req, _) = ControlRequest::new(
            "engine.execute",
            json!({"command": "parameters.list", "params": {}, "allow_paths": [dir_a.to_string_lossy()], "allow_open_design": "yes"}),
        );
        let Outcome::Done(bad_flag) = handle(&mut app, &ctx, &bad_flag_req) else { panic!("expected immediate refusal") };
        assert!(bad_flag["error"].as_str().is_some_and(|e| e.contains("allow_open_design")), "{bad_flag}");

        let (open_req, _) = ControlRequest::new(
            "engine.execute",
            json!({"command": "parameters.list", "params": {}, "allow_paths": [dir_a.to_string_lossy()], "allow_open_design": true}),
        );
        let Outcome::Done(open_reply) = handle(&mut app, &ctx, &open_req) else { panic!("expected immediate reply") };
        assert_eq!(open_reply["ok"], true, "allow_open_design: true keeps --connect without --allow-path working: {open_reply}");

        let (mut chat_req, _) =
            ControlRequest::new("engine.execute", json!({"command": "parameters.list", "params": {}, "allow_paths": [dir_a.to_string_lossy()]}));
        chat_req.chat_turn = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let Outcome::Done(chat_reply) = handle(&mut app, &ctx, &chat_req) else { panic!("expected immediate reply") };
        assert_eq!(chat_reply["ok"], true, "in-app assistant turn stays allowed on its tab: {chat_reply}");

        // `file.new {new_tab: true}` from session A while B is active opens a fresh tab without touching B.
        let new_tab = call_as(&mut app, &dir_a, "engine.execute", json!({"command": "file.new", "params": {"new_tab": true}}));
        assert_eq!(new_tab["ok"], true, "new_tab from A must succeed: {new_tab}");
        assert_eq!(app.docs.count(), 3);

        // Pending confined screenshot TOCTOU (#26031): accepted while A's design is active, then
        // refused before capture/collection if B's design becomes active or A's tab is saved into B.
        assert_eq!(call_as(&mut app, &dir_a, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_a}}))["ok"], true);
        let shot_path = dir_a.join("toctou.png").to_string_lossy().to_string();
        let (shot_req, shot_rx) = ControlRequest::new("ui.screenshot", json!({"path": shot_path, "allow_paths": [dir_a.to_string_lossy()]}));
        app.run_control(&ctx, shot_req);
        assert_eq!(app.shots.pending.len(), 1);
        assert_eq!(call_as(&mut app, &dir_b, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_b}}))["ok"], true);
        app.refuse_out_of_scope_shots();
        let shot_reply = shot_rx.try_recv().expect("switched-tab screenshot must be refused");
        assert_eq!(shot_reply["ok"], false, "{shot_reply}");
        assert!(shot_reply["error"].as_str().is_some_and(|e| e.contains("outside the folders this caller may use")), "{shot_reply}");
        assert!(app.shots.pending.is_empty() && app.shots.queued.is_empty());
        assert!(!dir_a.join("toctou.png").exists());

        // Queued `file_load` TOCTOU (#26031): a confined `drawing.export` queued while A's tab is
        // active is refused in `file_load::start` if the active design moves under `dirB` before start.
        #[cfg(not(target_arch = "wasm32"))]
        {
            assert_eq!(
                call_as(&mut app, &dir_a, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_a}}))["ok"],
                true
            );
            let export_path = dir_a.join("queued.pdf").to_string_lossy().to_string();
            let (exp_tx, exp_rx) = std::sync::mpsc::channel();
            let mut queued_req = crate::file_load::Request::new(&export_path, crate::file_load::Kind::ExportSheet);
            queued_req.reply = Some(exp_tx);
            queued_req.scope = Some(vfs::PathScope::new([dir_a.clone()]));
            queued_req.confined_active_design = true;
            app.file_load.queued.push_back(queued_req);
            assert_eq!(
                call_as(&mut app, &dir_b, "engine.execute", json!({"command": "document.activate", "params": {"document_id": id_b}}))["ok"],
                true
            );
            crate::file_load::tick(&mut app, &ctx);
            let exp_reply = exp_rx.try_recv().expect("queued out-of-scope export must be refused");
            assert_eq!(exp_reply["ok"], false, "{exp_reply}");
            assert!(exp_reply["error"].as_str().is_some_and(|e| e.contains("outside the folders this caller may use")), "{exp_reply}");
            assert!(!dir_a.join("queued.pdf").exists());
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn forms_inspection_keeps_the_editor_camera_in_a_single_body_design() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length":10,"width":10,"height":2})).unwrap();
        h.app.run("form.prototype.create", json!({"size":40,"segments":[1,1,1]})).unwrap();
        h.frames(2);
        h.call("ui.camera", json!({"target":[1,2,3],"distance":120,"yaw":0.3,"pitch":0.7}));
        let before = json!(h.app.cam);
        for _ in 0..3 {
            let reply = h.call("engine.execute", json!({"command":"form.prototype.inspect"}));
            assert_eq!(reply["ok"], true);
            h.frames(2);
            assert_eq!(json!(h.app.cam), before, "inspecting Forms must not refit the preceding CAD body");
        }
    }
    #[test]
    fn world_eye_and_orbit_angles_keep_their_meaning_in_each_viewport() {
        use cad_values::Vec3;
        use solidcraft_viewport::UpAxis;

        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        crate::documents::open_tab(&mut h.app, solidcraft_engine_app::session()).unwrap();
        let tab = h.app.docs.slot(0).unwrap().tab;
        for (axis, orbit_eye) in [(UpAxis::Y, Vec3::new(0.0, 0.0, 100.0)), (UpAxis::Z, Vec3::new(0.0, -100.0, 0.0))] {
            h.app.set_up_axis(axis);
            h.app.docs.slot_for_tab_mut(tab).unwrap().cam.up = axis;
            for (camera, eye, screen_up) in [
                (json!({"eye":[0,-100,0],"target":[0,0,0],"up":[1,0,0]}), Vec3::new(0.0, -100.0, 0.0), Vec3::X),
                (json!({"target":[0,0,0],"yaw":0,"pitch":0,"distance":100}), orbit_eye, axis.dir()),
            ] {
                let params = json!({"command":"view.apply","params":{"camera":camera}});
                let reply = h.call("engine.execute", params.clone());
                assert_eq!(reply["ok"], true, "{reply}");
                let (req, rx) = ControlRequest::new("engine.execute", params);
                h.app.run_background_control_request(&h.ctx, tab, req);
                let reply = rx.try_recv().unwrap();
                assert_eq!(reply["ok"], true, "{reply}");
                for cam in [h.app.cam, h.app.docs.slot_for_tab(tab).unwrap().cam] {
                    assert_eq!(cam.up, axis);
                    assert!(cam.eye().dist(eye) < 1e-9 && cam.basis().1.dist(screen_up) < 1e-9, "{cam:?}");
                }
            }
        }
    }

    /// `ui.camera` reads the camera and sets it; its reply, passed back, sets the same view
    /// again. Fields left out keep their values, `fit` frames occurrences, and a refused field
    /// changes nothing.
    #[test]
    fn ui_camera_reads_sets_and_replays_the_view() {
        let mut s = solidcraft_engine_app::session();
        for (name, x) in [("A", 0), ("B", 100)] {
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({ "name": name })).unwrap();
            s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let mut h = crate::scenario::Harness::new();
        *h.app = SolveApp::new(s, Services::default());
        h.frames(2);
        let before = h.app.cam;
        // Reading during an animated view change leaves it running (no frames run between).
        fn raw(h: &mut crate::scenario::Harness, method: &str, params: Value) -> Value {
            let (req, _rx) = ControlRequest::new(method, params);
            match handle(&mut h.app, &h.ctx, &req) {
                Outcome::Done(v) => v,
                Outcome::Screenshot { .. } | Outcome::Deferred => Value::Null,
            }
        }
        raw(&mut h, "ui.view", json!({"view": "top", "animate": true}));
        let r = raw(&mut h, "ui.camera", Value::Null);
        assert!(r["ok"] == true && h.app.cam_anim.is_some(), "{r}");
        // Setting it, even to where it is now, ends the animation there.
        let yaw = h.app.cam.yaw;
        let r = raw(&mut h, "ui.camera", json!({ "yaw": yaw }));
        assert!(r["ok"] == true && h.app.cam_anim.is_none(), "{r}");
        h.app.cam = before;
        let mut cam = |p: Value| {
            let r = h.call("ui.camera", p);
            assert_eq!(r["ok"], true, "{r}");
            (r["result"].clone(), h.app.cam)
        };
        let (start, now) = cam(json!({}));
        // Test change: a reply always says its frame, null for none (#6455).
        assert_eq!(start, json!(now.captured()));
        let (set, _) = cam(json!({"target": [5, 6, 7], "yaw": 0.5, "pitch": -0.25, "distance": 300}));
        assert_eq!(
            (set["target"].clone(), set["yaw"].clone(), set["pitch"].clone(), set["distance"].clone()),
            (json!([5.0, 6.0, 7.0]), json!(0.5), json!(-0.25), json!(300.0))
        );
        assert_eq!(set["roll"], start["roll"], "a field left out keeps its value");
        let (top, _) = cam(json!({"pitch": std::f64::consts::FRAC_PI_2}));
        assert!(top["pitch"].as_f64().unwrap() < std::f64::consts::FRAC_PI_2, "straight down keeps a heading: {top}");
        let (again, now) = cam(set.clone());
        // Test change: a reply always says its frame, null for none (#6455).
        assert_eq!((again, json!(now.captured())), (set.clone(), set.clone()), "the reply sets the same view again");
        let (fit, _) = cam(json!({"fit": ["B"]}));
        let t: Vec<f64> = fit["target"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        // Framed as Fit frames (the viewport's panels shift the target a little): on B, not A.
        assert!((100.0..120.0).contains(&t[0]) && (0.0..20.0).contains(&t[1]) && (0.0..10.0).contains(&t[2]), "{fit}");
        assert_eq!(fit["yaw"], set["yaw"], "fit keeps the direction");
        let fov = h.app.cam.fov + 0.25;
        for bad in [
            json!({"zoom": 2}),
            json!({"distance": -1}),
            json!({"distance": 1e300}),
            json!({"pitch": 2}),
            json!({"yaw": "x"}),
            json!({"fov": fov}),
            json!({"up": "y"}),
            json!({"yaw": 1, "fit": ["Nope"]}),
            json!({"fit": []}),
            json!({"fit": 1}),
            json!([1, 2]),
        ] {
            let before = h.app.cam;
            let r = h.call("ui.camera", bad.clone());
            assert_eq!(r["ok"], false, "{bad}: {r}");
            assert_eq!(h.app.cam, before, "{bad}");
        }
        // Nothing shown: nothing to fit.
        let mut empty = crate::scenario::Harness::new();
        let before = empty.app.cam;
        let r = empty.call("ui.camera", json!({"yaw": 1, "fit": true}));
        assert!(r["ok"] == false && empty.app.cam == before, "{r}");
    }

    /// With Perspective view on, `ui.camera` reports the angle the window draws with (#5364) and
    /// its reply replays; another angle is refused, naming the preference. A sketch draws parallel.
    #[test]
    fn ui_camera_reports_the_drawn_angle_and_its_reply_replays() {
        let mut h = crate::scenario::Harness::new();
        h.call("ui.set", json!({"perspective": true}));
        h.call("ui.prefs", json!({"perspective_fov": 1.0}));
        let read = h.call("ui.camera", Value::Null);
        assert_eq!(read["result"]["fov"], json!(1.0), "{read}");
        let stored = h.app.cam.fov;
        let again = h.call("ui.camera", read["result"].clone());
        assert_eq!(again["result"], read["result"], "the reply replays");
        assert_eq!(h.app.cam.fov, stored, "the camera's own angle is left as it was");
        let refused = h.call("ui.camera", json!({"fov": 0.6}));
        assert!(refused["ok"] == false && refused["error"].as_str().unwrap().contains("ui.prefs {perspective_fov}"), "{refused}");
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert_eq!(h.call("ui.camera", Value::Null)["result"]["fov"], json!(0.0), "a sketch draws parallel");
    }

    /// `ui.start` params set what a dialog opens on: Drive Joints on a joint (by name or id) at
    /// the given values, driving nothing yet. A param it doesn't take is refused and closes it.
    #[test]
    fn ui_start_params_open_drive_joints_where_asked() {
        let mut s = solidcraft_engine_app::session();
        for (name, x) in [("A", 0), ("B", 30), ("C", 60)] {
            s.execute("component.activate", &json!({"component": "root"})).unwrap();
            s.execute("component.create", &json!({ "name": name })).unwrap();
            s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [x, 0, 0]})).unwrap();
        }
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("occurrence.ground", &json!({"occurrence": "A:1", "grounded": true})).unwrap();
        let at = |o: &str, x: i32| json!({"occurrence": o, "point": [x, 10, 5], "z": [1, 0, 0]});
        s.execute("joint.create", &json!({"type": "revolute", "a": at("A", 25), "b": at("B", 25), "flip": true, "name": "Hinge"})).unwrap();
        s.execute("joint.create", &json!({"type": "slider", "a": at("B", 55), "b": at("C", 55), "flip": true, "name": "Rail"})).unwrap();
        let mut h = crate::scenario::Harness::new();
        *h.app = SolveApp::new(s, Services::default());
        let before = h.app.session.doc.clone();
        let drive = |h: &crate::scenario::Harness| match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Assembly(crate::dialogs_assembly::Asm::Drive { joint, values, .. })) => {
                (h.app.session.doc.assembly.joints[*joint].name.clone(), values.clone())
            }
            other => panic!("{other:?}"),
        };
        let r = h.call("ui.start", json!({"command": "joint.drive", "params": {"joint": "Rail", "values": [12.5]}}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(drive(&h), ("Rail".to_string(), vec!["12.5 mm".to_string()]));
        let hinge = h.app.session.doc.assembly.joints[0].id;
        h.call("ui.start", json!({"command": "joint.drive", "params": {"joint": hinge, "values": ["45 deg"]}}));
        assert_eq!(drive(&h), ("Hinge".to_string(), vec!["45 deg".to_string()]));
        assert_eq!(h.app.session.doc, before, "nothing is driven until OK");
        for bad in [json!({"joint": "Nope"}), json!({"joint": "Rail", "value": 3}), json!({"values": [1, 2]}), json!({"values": [f64::MAX]})] {
            let r = h.call("ui.start", json!({"command": "joint.drive", "params": bad}));
            assert_eq!(r["ok"], false, "{bad}: {r}");
            assert!(h.app.dialog.is_none(), "{bad}");
        }
        for command in ["solid.fillet", "sketch.create", "inspect.zebra"] {
            let r = h.call("ui.start", json!({"command": command, "params": {"distance": 5}}));
            assert!(r["ok"] == false && r["error"].as_str().unwrap().contains("takes no ui.start params"), "{r}");
            assert!(h.app.dialog.is_none() && h.app.tool.is_none() && h.app.session.analysis.is_none(), "{command} started nothing");
        }
        // Extrude takes a sketch (#6940) and nothing else: an unknown param is refused by name.
        let r = h.call("ui.start", json!({"command": "solid.extrude", "params": {"distance": 5}}));
        assert!(r["ok"] == false && r["error"].as_str().unwrap().contains("unknown param `distance`"), "{r}");
        assert!(h.app.dialog.is_none() && h.app.tool.is_none(), "Extrude started nothing");
    }

    /// #9087: the dialog is reported as data (its command, inputs and what OK runs), not as the
    /// form's Debug text; `ui.start` and `ui.editFeature` reply with what they opened, and the
    /// tool windows (Parameters, Bill of Materials) are reported by the command that opens them.
    #[test]
    fn dialogs_and_tool_windows_are_reported_as_data() {
        let mut s = solidcraft_engine_app::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let mut h = crate::scenario::Harness::new();
        *h.app = SolveApp::new(s, Services::default());
        let r = h.call("ui.start", json!({"command": "solid.fillet"}));
        let d = &r["result"]["dialog"];
        assert_eq!((&d["command"], &d["title"], &d["editing"]), (&json!("solid.fillet"), &json!("FILLET"), &Value::Null), "{r}");
        assert_eq!((&d["inputs"][0]["active"], &d["inputs"][0]["items"]), (&json!(true), &json!([])), "{r}");
        assert!(d["commands"].is_null() && d["waiting"].is_string(), "no edge picked yet: {r}");
        assert_eq!((&r["result"]["pending"], &r["result"]["windows"]), (&json!(false), &json!([])), "{r}");
        assert_eq!(h.call("ui.inspect", json!({}))["result"]["dialog"], *d, "ui.inspect reports the same");
        crate::dialogs::cancel(&mut h.app);

        let feature = h.app.session.doc.features[0].id;
        let r = h.call("ui.editFeature", json!({"feature": feature}));
        let d = &r["result"]["dialog"];
        assert_eq!((&d["command"], &d["editing"]), (&json!("solid.box"), &json!(feature)), "{r}");
        // OK rebuilds the feature in place, from what the form holds.
        let runs = &d["commands"][0];
        assert_eq!((&runs["command"], &runs["params"]["command"]), (&json!("timeline.redefine"), &json!("solid.box")), "{r}");
        assert_eq!((&runs["params"]["feature"], &runs["params"]["params"]["length"]), (&json!(feature), &json!("40")), "{r}");
        assert!(r["result"].get("marker").is_some(), "{r}");
        crate::dialogs::cancel(&mut h.app);

        for (command, windows) in
            [("parameters.change", json!(["parameters.change"])), ("assembly.bom", json!(["parameters.change", "assembly.bom"]))]
        {
            let r = h.call("ui.start", json!({"command": command}));
            assert_eq!((&r["result"]["dialog"], &r["result"]["tool"], &r["result"]["windows"]), (&Value::Null, &Value::Null, &windows), "{r}");
            assert_eq!(h.call("ui.inspect", json!({}))["result"]["windows"], windows, "{command}");
        }
        h.call("ui.help", json!({"item": "about"}));
        assert_eq!(
            h.call("ui.inspect", json!({}))["result"]["windows"],
            json!(["parameters.change", "assembly.bom", "about"]),
            "the Help menu's windows too"
        );

        // What is under the pointer is a selection-like item, not the viewport's Debug text.
        h.app.viewport.hover = Some(crate::viewport::Hit::Face { body: "Body1".into(), index: 2, point: cad_values::Vec3::new(1.0, 2.0, 3.0) });
        let hover = json!({"type": "face", "body": "Body1", "index": 2, "point": [1.0, 2.0, 3.0]});
        assert_eq!(h.call("ui.selection", json!({}))["result"]["hover"], hover);
    }

    /// #9087: a sample index that names no sample is refused, so an agent can tell a typo from
    /// a sample that opened. The index is checked before it reaches `open_sample`, which would
    /// otherwise drop it and reply `ok`.
    #[test]
    fn ui_home_refuses_a_sample_index_that_names_no_sample() {
        let mut h = crate::scenario::Harness::new();
        let count = solidcraft_engine::sample::samples().len();
        for bad in [json!({"sample": count}), json!({"sample": 99}), json!({"sample": -1})] {
            let r = h.call("ui.home", bad.clone());
            assert_eq!(r["ok"], false, "{bad}: {r}");
            let error = r["error"].as_str().unwrap_or_default();
            assert!(error.contains(&format!("0 to {}", count - 1)), "the error names the valid range: {bad}: {r}");
        }
        // A refused sample leaves Home as it was, even beside `open: false`.
        h.call("ui.home", json!({"open": true}));
        assert_eq!(h.call("ui.home", json!({"open": false, "sample": 99}))["ok"], false);
        assert_eq!(h.call("ui.home", json!({}))["result"]["open"], true, "Home is still open");
        // A sample that exists still opens.
        let r = h.call("ui.home", json!({"sample": 0}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["result"]["open"], true, "the sample was asked for: {r}");
    }

    /// A reply from a design with its own orientation carries `frame`; replaying it is not refused
    /// as an unknown field, and the design keeps its frame.
    #[test]
    fn a_reply_from_a_framed_design_replays_and_keeps_its_frame() {
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        let mut cam = solidcraft_viewport::Camera::default();
        cam.set_view(solidcraft_viewport::StandardView::Right);
        cam.pitch = 0.2;
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "front", "camera": cam}}));
        h.frames(3);
        let read = h.call("ui.camera", Value::Null)["result"].clone();
        assert!(read["frame"].is_object(), "{read}");
        let again = h.call("ui.camera", read.clone());
        assert_eq!(again["ok"], true, "{again}");
        assert_eq!(again["result"]["frame"], read["frame"]);
        assert!(h.app.session.doc.view_frame.is_some());
    }

    /// A design saved with its own orientation opens at it: its frame is the camera's, and Home is
    /// the one it was saved with.
    #[test]
    fn a_framed_design_reopens_at_its_own_home() {
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        h.call("ui.view", json!({"view": "home"}));
        h.frames(3);
        // A frameless design's Home, so the framed one below is shown to differ from it.
        let plain_home = h.app.cam.back();
        let mut cam = solidcraft_viewport::Camera::default();
        cam.set_view(solidcraft_viewport::StandardView::Right);
        cam.pitch = 0.2;
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "front", "camera": cam}}));
        h.call("ui.view", json!({"view": "home"}));
        h.frames(3);
        let frame = h.app.session.doc.view_frame.expect("the design has its own frame");
        let saved_home = h.app.cam.back();
        let apart = (saved_home.x - plain_home.x).abs() + (saved_home.y - plain_home.y).abs() + (saved_home.z - plain_home.z).abs();
        assert!(apart > 1e-3, "the framed Home must differ from the frameless one: {saved_home:?} vs {plain_home:?}");
        let path = h.dir.join("framed.solidcraft");
        h.app.run("file.save", json!({"path": path})).unwrap();
        h.app.run("file.new", json!({})).unwrap();
        assert_eq!(h.app.session.doc.view_frame, None);
        h.app.run("doc.open", json!({"path": path})).unwrap();
        assert_eq!(h.app.session.doc.view_frame, Some(frame));
        assert_eq!(h.app.cam.frame, Some(frame));
        h.call("ui.view", json!({"view": "home"}));
        h.frames(3);
        let home = h.app.cam.back();
        let gap = (saved_home.x - home.x).abs() + (saved_home.y - home.y).abs() + (saved_home.z - home.z).abs();
        assert!(gap < 1e-9, "Home after reopening looks {home:?}; it was {saved_home:?}");
    }

    /// A reply from a design in one frame, replayed after the frame changed, turns into the design's
    /// current frame and looks where it did.
    #[test]
    fn a_reply_from_another_frame_replays_to_the_same_view() {
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        let mut right = solidcraft_viewport::Camera::default();
        right.set_view(solidcraft_viewport::StandardView::Right);
        right.pitch = 0.2;
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "front", "camera": right}}));
        h.frames(3);
        let read = h.call("ui.camera", Value::Null)["result"].clone();
        let before = h.app.cam.back();
        h.call("engine.execute", json!({"command": "view.frame", "params": {"reset": true}}));
        let mut front = solidcraft_viewport::Camera::default();
        front.set_view(solidcraft_viewport::StandardView::Front);
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "top", "camera": front}}));
        h.frames(3);
        let again = h.call("ui.camera", read.clone());
        assert_eq!(again["ok"], true, "{again}");
        h.frames(3);
        let after = h.app.cam.back();
        let gap = (before.x - after.x).abs() + (before.y - after.y).abs() + (before.z - after.z).abs();
        assert!(gap < 1e-9, "the replay looks {after:?}; the reply looked {before:?}");
    }

    /// A full ui.camera reply taken before the design had its own frame says so (`frame: null`), and
    /// replayed after Set as it goes back to the view it was taken at. A partial update stays in
    /// the active frame, and a bad `frame` is refused, as the view commands refuse it.
    #[test]
    fn a_reply_taken_before_the_frame_was_set_replays_to_its_view() {
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        h.call("ui.view", json!({"view": "right"}));
        h.frames(3);
        let read = h.call("ui.camera", Value::Null)["result"].clone();
        assert_eq!(read["frame"], Value::Null, "a reply always says its frame: {read}");
        let before = h.app.cam.back();
        let mut front = solidcraft_viewport::Camera::default();
        front.set_view(solidcraft_viewport::StandardView::Front);
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "top", "camera": front}}));
        h.frames(3);
        let frame = h.app.session.doc.view_frame;
        assert!(frame.is_some() && h.app.cam.frame == frame);
        let again = h.call("ui.camera", read.clone());
        assert_eq!(again["ok"], true, "{again}");
        assert_eq!(again["result"]["frame"], serde_json::to_value(frame).unwrap(), "{again}");
        h.frames(3);
        let after = h.app.cam.back();
        let gap = (before.x - after.x).abs() + (before.y - after.y).abs() + (before.z - after.z).abs();
        assert!(gap < 1e-9, "the replay looks {after:?}; the reply looked {before:?}");
        // A partial update is in the active frame.
        let r = h.call("ui.camera", json!({"yaw": 0.25}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!((h.app.cam.frame, h.app.cam.yaw), (frame, 0.25));
        // A bad frame is refused and changes nothing.
        let kept = h.app.cam;
        for bad in
            [json!({"front": [0.9, 0.1, 0.0], "top": [0.0, 0.0, 1.0]}), json!({"front": [1.0, 0.0, 0.0], "top": [1.0, 0.0, 0.0]}), json!("front")]
        {
            let r = h.call("ui.camera", json!({"yaw": 1.0, "frame": bad}));
            assert_eq!(r["ok"], false, "{bad}: {r}");
            assert!(r.to_string().contains("frame"), "{r}");
            assert_eq!(h.app.cam, kept);
        }
    }

    /// Home is the design's own Home in the design's orientation everywhere: after Set Home and a Set
    /// as Front, Home animates to it without the frame change cutting the animation short, and
    /// ui.view home replies with the design's frame.
    #[test]
    fn home_turns_into_the_designs_orientation_everywhere() {
        use solidcraft_viewport::{Camera, StandardView};
        let mut h = crate::scenario::Harness::new();
        h.call("engine.execute", json!({"command": "solid.box", "params": {"length": 20, "width": 10, "height": 5}}));
        // Home looks along -Y (the Front view); the new Front below looks along +X, so the two differ.
        let mut look = Camera::default();
        look.set_view(StandardView::Front);
        h.call("engine.execute", json!({"command": "view.set_home", "params": {"camera": look}}));
        let mut from_right = Camera::default();
        from_right.set_view(StandardView::Right);
        from_right.pitch = 0.2;
        h.call("engine.execute", json!({"command": "view.frame", "params": {"set": "front", "camera": from_right}}));
        h.frames(3);
        // Not through h.call: it settles, and the animation would finish inside the call.
        let (req, _rx) = ControlRequest::new("ui.view", json!({"view": "home", "animate": true}));
        let _ = handle(&mut h.app, &h.ctx, &req);
        // Still in flight a couple of frames on: a frame change must not cancel it.
        h.frames(2);
        assert!(h.app.cam_anim.is_some(), "the Home animation is still running after two frames");
        h.frames(120);
        assert!(h.app.cam_anim.is_none(), "the Home animation finishes");
        let back = h.app.cam.back();
        assert!((back.y + 1.0).abs() + back.x.abs() + back.z.abs() < 1e-6, "Home looks along its saved direction: {back:?}");
        h.call("ui.view", json!({"view": "front"}));
        let reply = h.call("ui.view", json!({"view": "home"}));
        assert_eq!(reply["result"]["frame"], serde_json::to_value(h.app.session.doc.view_frame).unwrap(), "{reply}");
    }

    /// `ui.click` with `double: true` is one double-click to egui in a slow window too (safe
    /// graphics, half a second a frame): its events still come one a frame, and those frames are
    /// a 60 Hz step apart on egui's clock. On the window's clock the second click came past egui's
    /// double-click delay, so a double-click on a title block or a Browser row opened nothing.
    #[test]
    fn a_double_click_reaches_egui_in_a_slow_window() {
        let mut h = crate::scenario::Harness::new();
        h.frame_seconds = 0.5;
        // Not through h.call: it settles, and the clicks would be used up inside the call.
        let (req, _rx) = ControlRequest::new("ui.click", json!({"x": 200, "y": 150, "double": true}));
        let _ = handle(&mut h.app, &h.ctx, &req);
        // Each frame with a button event: (its presses, its releases, whether egui read a double-click).
        let mut buttons = Vec::new();
        while !h.app.synthetic.is_empty() {
            h.frame();
            let count =
                |down: bool| h.last_raw_events.iter().filter(|e| matches!(e, egui::Event::PointerButton { pressed, .. } if *pressed == down)).count();
            let (presses, releases) = (count(true), count(false));
            if presses + releases > 0 {
                buttons.push((presses, releases, h.ctx.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))));
            }
        }
        assert_eq!(buttons, [(1, 0, false), (0, 1, false), (1, 0, false), (0, 1, true)]);
    }

    /// External `document.selection` calls expose validated, active composer context pills (even
    /// when the 3D viewport selection is empty), omit removed pills, deduplicate in reading order,
    /// and never leak unsent drafts to `chat_turn: Some(...)` callers.
    #[test]
    fn document_selection_exposes_active_composer_pills_to_external_callers_only() {
        use solidcraft_engine::Sel;
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Body1"})).expect("a box");
        let face = h.app.session.execute("model.faces", &json!({"body": "Body1"})).expect("faces")["faces"][0].clone();
        let edge = h.app.session.execute("model.edges", &json!({"body": "Body1"})).expect("edges")["edges"][0].clone();
        let face_name = face["name"].as_str().expect("face name").to_string();
        let edge_name = edge["name"].as_str().expect("edge name").to_string();
        let vec3 = |v: &Value| cad_values::Vec3::new(v[0].as_f64().unwrap_or(0.0), v[1].as_f64().unwrap_or(0.0), v[2].as_f64().unwrap_or(0.0));
        let face_sel = Sel::Face { body: "Body1".into(), index: face["index"].as_u64().unwrap_or(0) as usize, point: vec3(&face["centroid"]) };
        let edge_sel = Sel::Edge { body: "Body1".into(), index: edge["index"].as_u64().unwrap_or(0) as usize, point: vec3(&edge["mid"]) };
        let body_sel = Sel::Body { name: "Body1".into() };

        // Empty 3D selection + validated Pick Context pill -> `selection` stays null, `picked_context` exposes the pill.
        h.app.session.selection.clear();
        crate::agent_chat::start_pick(&mut h.app, Some(0));
        let mut d = h.app.dialog.take().expect("the picker is open");
        d.active = 0;
        d.pick(&h.app.session, face_sel.clone());
        d.pick(&h.app.session, edge_sel.clone());
        d.active = 2;
        d.pick(&h.app.session, body_sel.clone());
        crate::agent_chat::pick_done(&mut h.app, &d).expect("OK");
        assert!(h.app.session.selection.is_empty());

        let reply = h.call("document.selection", json!({}));
        assert_eq!(reply["ok"], true, "{reply}");
        let result = &reply["result"];
        assert_eq!(result["selection"], Value::Null, "{result}");
        let picked = result["picked_context"].as_array().expect("picked_context array");
        assert_eq!(picked.len(), 1, "{result}");
        assert_eq!(picked[0]["id"], 1);
        assert_eq!(picked[0]["items"].as_array().map(Vec::len), Some(3));
        assert_eq!(picked[0]["items"][0]["names"], json!([face_name]));
        assert_eq!(picked[0]["items"][1]["names"], json!([edge_name]));
        assert_eq!(picked[0]["items"][2]["label"], "Body1");

        // Built-in Assistant mid-turn call (`chat_turn: Some(...)`) must ignore unsent composer draft pills.
        let (mut turn_req, _rx) = ControlRequest::new("document.selection", json!({}));
        turn_req.chat_turn = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let Outcome::Done(turn_reply) = handle(&mut h.app, &h.ctx, &turn_req) else {
            panic!("expected synchronous outcome");
        };
        assert_eq!(turn_reply["ok"], true, "{turn_reply}");
        assert_eq!(turn_reply["result"], json!({"selection": null}), "{turn_reply}");

        // Viewport selection + active composer pill -> `selection` stays viewport-only and `picked_context` is exposed to external callers only.
        h.app.session.selection = vec![face_sel.clone()];
        let combined = h.call("document.selection", json!({}));
        let combined_text = combined["result"]["selection"].as_str().expect("viewport selection");
        assert!(combined_text.starts_with("[Selected in SolidCraft right now:"), "{combined_text}");
        assert!(!combined_text.contains("Picked context in Assistant composer:"), "{combined_text}");
        assert!(combined["result"].get("picked_context").is_some(), "{combined}");

        let (mut turn_req2, _rx2) = ControlRequest::new("document.selection", json!({}));
        turn_req2.chat_turn = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let Outcome::Done(turn_reply2) = handle(&mut h.app, &h.ctx, &turn_req2) else {
            panic!("expected synchronous outcome");
        };
        let turn_text2 = turn_reply2["result"]["selection"].as_str().expect("viewport selection");
        assert!(turn_text2.starts_with("[Selected in SolidCraft right now:"), "{turn_text2}");
        assert!(!turn_text2.contains("Picked context in Assistant composer:"), "{turn_text2}");
        assert!(turn_reply2["result"].get("picked_context").is_none(), "{turn_reply2}");
        h.app.session.selection.clear();

        // Deleting the pill marker from `chat.input` drops it immediately even if `chat.pills` still holds it.
        h.app.agent_chat.input = "plain text without pill".into();
        assert!(!h.app.agent_chat.pills.is_empty());
        let cleared = h.call("document.selection", json!({}));
        assert_eq!(cleared["result"], json!({"selection": null}), "{cleared}");
        assert!(cleared["result"].get("picked_context").is_none(), "{cleared}");

        // Multiple pills: renumbered 1..N in reading order, deduplicated on repeat, unknown markers ignored.
        h.app.agent_chat.pills.clear();
        h.app.agent_chat.input = "compare  with ".into();
        crate::agent_chat::start_pick(&mut h.app, Some(14));
        let mut d_body = h.app.dialog.take().expect("body picker");
        d_body.active = 2;
        d_body.pick(&h.app.session, body_sel);
        crate::agent_chat::pick_done(&mut h.app, &d_body).expect("OK");
        let body_id = h.app.agent_chat.pills.last().expect("body pill").id;

        crate::agent_chat::start_pick(&mut h.app, Some(8));
        let mut d_face = h.app.dialog.take().expect("face picker");
        d_face.active = 0;
        d_face.pick(&h.app.session, face_sel);
        crate::agent_chat::pick_done(&mut h.app, &d_face).expect("OK");
        let face_id = h.app.agent_chat.pills.last().expect("face pill").id;

        // Repeat the face pill and prepend a stray unknown marker.
        h.app.agent_chat.input = format!("«99: unknown» {} and «{face_id}: repeat»", h.app.agent_chat.input);
        let multi = h.call("document.selection", json!({}));
        let multi_picked = multi["result"]["picked_context"].as_array().expect("two pills");
        assert_eq!(multi_picked.len(), 2, "{multi}");
        assert_eq!(multi_picked[0]["id"], 1);
        assert_eq!(multi_picked[0]["items"][0]["names"], json!([face_name]));
        assert_eq!(multi_picked[1]["id"], 2);
        assert_eq!(multi_picked[1]["items"][0]["label"], "Body1");
        assert_ne!(face_id, body_id);
    }
}
