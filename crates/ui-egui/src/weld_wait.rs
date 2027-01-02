//! Moves and joint commands asked for while a weld's bead is still being built (W588). They need the bead: every part it
//! touches goes along with a move and is held by a joint. Run at once they build it on the window thread, which then
//! stands still. So in the open app they wait in the queue of the commands computed off the window thread
//! ([`crate::deferred`]), with its Cancel, its row in the operations panel and its place with the design's tab, and are
//! done by themselves once the beads are ready.
//!
//! What is asked for after them waits behind them, a save and a dialog's OK too, or is refused where its caller reads
//! the answer at once: done first, it would come out of turn and Undo would take back the wrong step. A program's
//! command never waits here: its caller reads the answer, so it builds the beads it needs, as in the command line.

use std::sync::Arc;

use serde_json::Value;
use solidcraft_engine::doc::Document;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// Hiding or showing a part: done at once whatever waits, as it moves nothing and changes no edit's turn. (Undo then
/// takes back the waiting move first, the hiding after it.)
const SHOWS: &str = "browser.visibility";

/// Save and Save As in the queue, by these names: no commands, but what the window does for them, its questions
/// included, once their turn comes ([`saves`]).
pub(crate) const SAVE: &str = "ui.save";
pub(crate) const SAVE_AS: &str = "ui.save_as";

/// A command Undo took out of the queue, with the design and its history as they were then: Redo brings it back only
/// where they are so again.
pub(crate) struct Undone {
    id: String,
    params: Value,
    steps: (usize, usize),
    doc: Arc<Document>,
    /// A drag's: where the parts were shown.
    dropped: Option<crate::weld_drag::Dropped>,
    /// A rule's: which draft is waiting for its ID.
    rule: Option<crate::dialogs_motion::configuration_rules_ui::Change>,
}

/// Other commands that come out of turn while a move waits, though they add no undo step: they open or close an edit,
/// put parts back or show them elsewhere, or choose the component a move goes to.
const IN_TURN: [&str; 9] = [
    "assemble.begin",
    "assemble.cancel",
    "assemble.finish",
    "component.activate",
    "component.activate.parent",
    "component.edit_in_place",
    "explode.show",
    "sketch.create3d",
    "sketch.edit",
];

/// The commands that wait, besides those of the joints: the window reads nothing of their answers.
const WAITS: &[&str] = &[
    "assembly.constraint.create",
    "assembly.constraint.edit",
    "component.capture_position",
    "component.from_bodies",
    "component.move_bodies",
    "component.move_sketches",
    "component.rename",
    "component.revert_position",
    "occurrence.drag",
    "occurrence.enable",
    "occurrence.ground",
    "occurrence.move",
    "solid.move",
    "weld.suppress",
];

/// Edits that wait only where the joints solved after them would move a part a weld may hold (W897), and whose answers
/// the window does not need. Any other edit that would is refused ([`too_early`]): its caller goes on with the answer.
const WAITS_IF_MOVING: &[&str] = &[
    "parameters.delete",
    "selection.delete",
    "timeline.move_many",
    "weld.delete",
    "weld.execution_class",
    "weld.rename",
    "weld.renumber",
    "weld.symbol.delete",
    "weld.symbol.look",
    "weld.symbol.place",
    "weld.symbol.visibility",
];

/// The configuration command whose answer the window reads: what the row could not take.
const CONFIG_ANSWERS: &str = "config.update_from_design";

#[cfg(test)]
thread_local! {
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Until the returned guard is dropped, this thread's window finds beads still being built.
#[cfg(test)]
pub(crate) fn hold() -> impl Drop {
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            HELD.with(|h| h.set(false));
        }
    }
    HELD.with(|h| h.set(true));
    Release
}

/// Whether the beads command `id` needs are still being built.
pub(crate) fn needs_beads(app: &SolveApp, id: &str) -> bool {
    needs_beads_in(&app.session, &app.weld_ahead, id)
}

/// [`needs_beads`] of a design, shown or not, with the parts `ahead` of it.
pub(crate) fn needs_beads_in(session: &solidcraft_engine::Session, ahead: &crate::weld_drag::Ahead, id: &str) -> bool {
    #[cfg(test)]
    if HELD.with(std::cell::Cell::get) {
        return true;
    }
    session.waits_for_weld_beads_on(id, ahead.world(session))
}

/// Whether the window's commands may wait now: not those run at once ([`SolveApp::runs_now`]), nor where nothing is
/// computed beside the window (the web app).
pub(crate) fn may_wait(app: &SolveApp) -> bool {
    !app.runs_now && app.apply_off_thread.is_some()
}

/// Whether something of the design shown waits for a weld's bead, or behind what does. A save does not count: it goes
/// after all of them, and holds up nothing.
pub(crate) fn waiting(app: &SolveApp) -> bool {
    app.weld_wait.is_some() && computes(app)
}

/// Whether a command, no save, is computed beside the window or stands in the queue, waiting for a weld or not.
fn computes(app: &SolveApp) -> bool {
    app.deferred.is_some() || app.deferred_queue.iter().any(|(id, ..)| !is_save(id))
}

/// Whether something asked for in the design shown is still to come that does not stand in the queue: an OK that is
/// held or computed, a Delete being checked, or commands kept while the design was rebuilt (not during the rebuild, when the design is only shown).
fn still_comes(app: &SolveApp) -> bool {
    app.weld_ahead.dragging()
        || app.applying.is_some()
        || app.delete_check.is_some()
        || (!app.session.provisional && crate::file_load::rebuild_pending(app))
        || app.dialog.as_ref().is_some_and(ok_held)
}

/// Whether OK of `d` was pressed and is held.
pub(crate) fn ok_held(d: &Dialog) -> bool {
    d.op_auto.ok_waiting.is_some()
}

/// Whether a Delete of the design shown asks what may go with it, not answered yet. (Answered Delete, it is an OK being
/// computed or held.)
pub(crate) fn delete_asked(app: &SolveApp) -> bool {
    let asks = |d: &Dialog| matches!(d.kind, Kind::ConfirmDelete { .. }) && !ok_held(d) && app.applying.is_none();
    app.menu.confirm.as_ref().is_some_and(|asked| asked.session == app.session.uid) || app.dialog.as_ref().is_some_and(asks)
}

/// Whether the design shown lacks something the user asked for already: the one rule for every save and close. A save
/// waits for it, and a design with it is as unsaved as one with changes.
pub(crate) fn pending(app: &SolveApp) -> bool {
    computes(app) || still_comes(app)
}

/// Whether command `id` is one that waits for the beads it needs.
fn waits(id: &str) -> bool {
    let named = WAITS.contains(&id) || WAITS_IF_MOVING.contains(&id);
    let family = id.starts_with("joint.") || (id.starts_with("config.") && id != CONFIG_ANSWERS);
    (named || family) && solidcraft_engine::find_command(id).is_some_and(|spec| spec.undoable)
}

/// Whether the edits `steps`, run now, would build a bead in the window first: one reads what the welds hold, or the
/// joints would move a part. Not a move of bodies among several steps, which builds it where it runs, as ever, nor a
/// weld placed: Done waited for the beads ([`holds_ok`]). (A frame of a drag never asks: [`may_wait`].)
pub(crate) fn come_too_early(app: &SolveApp, steps: &[(String, Value)]) -> bool {
    let as_ever = |id: &str| ["solid.move", "weld.create"].contains(&id);
    if !may_wait(app) || steps.iter().any(|(id, _)| as_ever(id)) {
        return false;
    }
    let reads = |id: &str| id == "timeline.redefine" || id.starts_with("config.");
    if steps.iter().any(|(id, _)| reads(id) && needs_beads(app, id)) {
        return true;
    }
    app.session.edits_wait_for_weld_beads(steps)
}

/// Why edit `id`, which came too early and cannot wait, is refused, said in the status line as well.
pub(crate) fn too_early(app: &mut SolveApp, id: &str) -> String {
    let why = tr!("ui.weld.edit_later", name = &crate::agent_label::name(label(id)));
    app.set_localized_status(why.clone(), true);
    why
}

/// Whether command `id`, which writes a component to a file, comes too early or behind what waits: said before a file is
/// asked for (W960).
pub(crate) fn refuses_file(app: &mut SolveApp, id: &str) -> bool {
    if refuses(app) {
        return true;
    }
    let early = come_too_early(app, &[(id.to_owned(), Value::Null)]);
    if early {
        too_early(app, id);
    }
    early
}

/// Whether `id` is a save in the queue.
pub(crate) fn is_save(id: &str) -> bool {
    [SAVE, SAVE_AS].contains(&id)
}

/// The command whose name `id` in the queue is shown by.
pub(crate) fn label(id: &str) -> &str {
    match id {
        SAVE => "file.save",
        SAVE_AS => "file.save_as",
        id => id,
    }
}

/// The names of the command that waits for a bead, while none is computing, and of the weld it waits for.
pub(crate) fn first(app: &SolveApp) -> Option<(String, String)> {
    let (id, ..) = app.deferred_queue.first().filter(|_| waiting(app) && app.deferred.is_none())?;
    let weld = app.session.weld_awaited().unwrap_or_else(|| tr!("ui.weld.a_weld").to_string());
    Some((crate::agent_label::name(label(id)), weld))
}

/// What the row of that command says in the operations panel.
pub(crate) fn reason(app: &SolveApp) -> Option<String> {
    first(app).map(|(_, weld)| tr!("ui.weld.waits_for", weld = &weld))
}

/// Why an edit that cannot wait is refused while something waits, else `None`.
pub(crate) fn refusal(app: &SolveApp) -> Option<String> {
    if !may_wait(app) || !waiting(app) {
        return None;
    }
    let computing = app.deferred.as_ref().map(|job| job.command.0.as_str());
    let id = computing.or_else(|| app.deferred_queue.first().map(|(id, ..)| id.as_str())).unwrap_or_default();
    Some(tr!("ui.weld.after_wait", name = &crate::agent_label::name(label(id))))
}

/// [`refusal`], said in the status line: true when refused.
pub(crate) fn refuses(app: &mut SolveApp) -> bool {
    let Some(why) = refusal(app) else { return false };
    app.set_localized_status(why, true);
    true
}

/// A drag cannot start yet ([`crate::weld_drag::begin`]): the status line says so, and the press draws no selection box.
pub(crate) fn refuse_drag(app: &mut SolveApp) {
    app.set_localized_status(tr!("ui.weld.drag_later").to_string(), false);
    app.viewport.refused_press = true;
}

/// The weld still being built that Done on the Weld panel's weld waits for: they may be on one joint, which only its bead
/// tells ([`solidcraft_engine::Session::weld_to_compare`]).
fn compared_with(app: &SolveApp, d: &Dialog) -> Option<String> {
    if !matches!(d.kind, Kind::Weld(_)) {
        return None;
    }
    #[cfg(test)]
    if HELD.with(std::cell::Cell::get) {
        return Some("W1".to_owned());
    }
    app.session.weld_to_compare(&crate::dialogs_weld::request(d).ok()?)
}

/// Whether OK of dialog `d`, pressed now (`ok`) or before, waits: behind a move that waits for a bead, for the
/// beads that New Component's moves need, which it makes in one step with the component, or for the weld that is there
/// already, it may be, on the joint the Weld panel's is for ([`compared_with`]).
pub(crate) fn holds_ok(app: &mut SolveApp, d: &Dialog, ok: bool) -> bool {
    if !may_wait(app) || !(ok || ok_held(d)) {
        return false;
    }
    let moves_bodies = matches!(d.kind, Kind::Assembly(crate::dialogs_assembly::Asm::NewComponent { .. }))
        && d.inputs.first().is_some_and(|picked| !picked.items.is_empty());
    let held = waiting(app) || (moves_bodies && needs_beads(app, "solid.move"));
    let there = if held { None } else { compared_with(app, d) };
    // (or for the beads there are, where the joints solved with the new weld need what they hold)
    let held = held || (there.is_none() && matches!(d.kind, Kind::Weld(_)) && needs_beads(app, "weld.create"));
    if ok && let Some(weld) = &there {
        app.set_localized_status(tr!("ui.weld.done_waits", weld = weld), false);
    } else if held && ok {
        app.set_localized_status(tr!("ui.weld.ok_waits").to_string(), false);
    }
    held || there.is_some()
}

/// Whether Undo or Redo goes to the drawing shown: its steps are not the model's, which something waits to change.
fn drawing_takes(app: &mut SolveApp, id: &str, params: &Value) -> bool {
    matches!(id, "edit.undo" | "edit.redo") && crate::workspace::command_receiver(app, id, params).is_ok() && !app.session.model_focus
}

/// What the window's command `id` answers instead of running now: it waits (`Null`), or is refused. `None`: it runs.
pub(crate) fn before(app: &mut SolveApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    // (behind commands kept for a design being rebuilt it waits with those)
    if !may_wait(app) || crate::file_load::rebuild_pending(app) {
        return None;
    }
    if id == "edit.undo" && crate::weld_drag::give_up(app) {
        return Some(Ok(Value::Null));
    }
    if id == "edit.redo"
        && let Some(again) = redo(app)
    {
        return Some(again);
    }
    // (a new edit ends what could be redone)
    if !app.weld_undone.is_empty()
        && (!waiting(app) || waits(id) || id == SHOWS)
        && solidcraft_engine::find_command(id).is_some_and(|spec| spec.undoable)
    {
        app.weld_undone.clear();
    }
    if !waiting(app) {
        if waits(id) && !WAITS_IF_MOVING.contains(&id) {
            if !needs_beads(app, id) {
                return None;
            }
        } else if !come_too_early(app, &[(id.to_owned(), params.clone())]) {
            return None;
        } else if !waits(id) {
            return Some(Err(too_early(app, id)));
        }
    } else if !waits(id) && !matches!(id, "edit.undo" | "edit.redo") {
        // (a drawing's own edits read no part)
        let edits = solidcraft_engine::find_command(id).is_some_and(|spec| spec.undoable && spec.part != solidcraft_engine::cmd::Part::Drawing);
        if (!edits && !IN_TURN.contains(&id)) || id == SHOWS {
            return None;
        }
        return refusal(app).map(|why| {
            app.set_localized_status(why.clone(), true);
            Err(why)
        });
    } else if drawing_takes(app, id, params) {
        return None;
    }
    wait(app, id, params, crate::operations::serial());
    Some(Ok(Value::Null))
}

/// Whether a command asked to run off the window thread waits its turn behind one that waits for a bead.
pub(crate) fn behind(app: &mut SolveApp, id: &str, params: &Value, serial: u64) -> bool {
    if id == "edit.undo" && may_wait(app) && crate::weld_drag::give_up(app) {
        return true;
    }
    // Saving a rule asks directly for a worker. It still waits for the beads it reads, as in `before`.
    let behind = may_wait(app) && ((waiting(app) && !drawing_takes(app, id, params)) || (id == "config.rule" && needs_beads(app, id)));
    if behind {
        wait(app, id, params, serial);
    }
    behind
}

/// Whether a save asked for in the window waits, for what is [`pending`] or behind a save that waits: the file would
/// lack it. The same save asked for twice is done once.
pub(crate) fn save_behind(app: &mut SolveApp, id: &str, params: Value) -> bool {
    // (a drag let go that still computes for no weld lands at once, as before any save)
    if app.released.is_some() && !waiting(app) {
        crate::joint_drag::land(app);
    }
    let behind = may_wait(app) && (pending(app) || save_waits(app));
    if behind {
        app.deferred_queue.retain(|(q, ..)| q != id);
        wait(app, id, &params, crate::operations::serial());
    }
    behind
}

/// Whether a save of the design shown waits in the queue.
pub(crate) fn save_waits(app: &SolveApp) -> bool {
    app.deferred_queue.iter().any(|(id, ..)| is_save(id))
}

/// Take the saves out of the queue.
pub(crate) fn drop_saves(app: &mut SolveApp) {
    app.deferred_queue.retain(|(id, ..)| !is_save(id));
}

/// A command of the queue was refused or cancelled: a save behind it does not go on, nor a close that waits for it. The
/// user sees why, and the design as it is, first.
pub(crate) fn failed(app: &mut SolveApp) {
    app.save_all_waits = false;
    if save_waits(app) {
        drop_saves(app);
        crate::documents::save_dropped(app);
    }
}

/// OK of a dialog was refused: a save that waited for it does not go on either. (One refused while a move still waits
/// is no OK that waited.)
pub(crate) fn ok_refused(app: &mut SolveApp) {
    if !waiting(app) {
        failed(app);
    }
}

/// Do the save `id` whose turn has come, as if asked for now; false for any other command.
pub(crate) fn saves(app: &mut SolveApp, id: &str, params: &Value) -> bool {
    if !is_save(id) {
        return false;
    }
    settle(app);
    match id {
        SAVE => crate::toolbar::save(app),
        _ => {
            let text = |i: usize| params.get(i).and_then(Value::as_str).unwrap_or_default();
            crate::toolbar::save_as_named(app, text(0), text(1));
        }
    }
    // A save that finished here (no thread, or nothing to write) answers a tab waiting to close.
    if !app.file_picker_busy() {
        crate::documents::saved_for_close(app);
    }
    true
}

/// Queue command `id` ([`enqueue`]), which waits for a weld's bead or behind what does; an Undo takes back the last
/// command asked for since one waits, which is not done yet.
fn wait(app: &mut SolveApp, id: &str, params: &Value, serial: u64) {
    if id == "edit.undo" && take_back(app) {
        return;
    }
    // (a save behind a command computed as ever, a parameter say, waits for no weld)
    let own = !is_save(id) || !computes(app);
    enqueue(app, id, params.clone(), serial);
    if own && app.weld_wait.is_none() {
        app.weld_wait = Some(crate::now_ms());
    }
}

/// Put command `id` in the queue, a save behind all, any other before the saves.
pub(crate) fn enqueue(app: &mut SolveApp, id: &str, params: Value, serial: u64) {
    let queue = &mut app.deferred_queue;
    let mut at = if is_save(id) { queue.len() } else { queue.iter().position(|(q, ..)| is_save(q)).unwrap_or(queue.len()) };
    if crate::deferred::replaced_by_a_later_one(id) && at > 0 && queue.get(at - 1).is_some_and(|(q, ..)| q == id) {
        at -= 1;
        queue.remove(at);
    }
    queue.insert(at, (id.to_string(), params, serial));
}

/// Take the last command out of the queue, no save and none asked for before the first that waits for a bead. False
/// where there is none: the Undo is one of the design's own steps.
fn take_back(app: &mut SolveApp) -> bool {
    let queue = &app.deferred_queue;
    let Some(first) = queue.iter().position(|(id, ..)| waits(id)) else { return false };
    let Some(last) = queue.iter().rposition(|(id, ..)| !is_save(id)).filter(|last| *last >= first) else { return false };
    let (id, params, serial) = app.deferred_queue.remove(last);
    let (steps, doc) = (steps(app), app.session.doc.clone());
    let dropped = crate::weld_drag::dropped(app, serial);
    let rule = app.changing_rule.take_if(|change| change.serial == serial);
    app.weld_undone.push(Undone { id, params, steps, doc, dropped, rule });
    crate::operations::ended(app, &format!("history:{serial}"), crate::operations::Outcome::Cancelled);
    // (nothing left that waits for a bead: what was asked for before goes on as ever)
    if last == first && app.deferred.as_ref().is_none_or(|job| !waits(&job.command.0)) {
        app.weld_wait = None;
    }
    true
}

/// How many steps the design shown can undo and redo.
fn steps(app: &SolveApp) -> (usize, usize) {
    (app.session.undo.len(), app.session.redo.len())
}

/// Whether the design and its history are as when `undone` was taken back.
fn fits(app: &SolveApp, undone: &Undone) -> bool {
    undone.steps == steps(app) && (Arc::ptr_eq(&undone.doc, &app.session.doc) || *undone.doc == *app.session.doc)
}

/// Whether Undo has a waiting command to take back.
pub(crate) fn can_take_back(app: &SolveApp) -> bool {
    may_wait(app) && waiting(app) && app.deferred_queue.iter().any(|(id, ..)| waits(id))
}

/// Whether the next Redo brings back a command that Undo took out of the queue.
pub(crate) fn can_redo(app: &SolveApp) -> bool {
    may_wait(app) && app.weld_undone.last().is_some_and(|undone| fits(app, undone))
}

/// Ask again for the command Undo took back last, where that was the last thing undone: it waits as before, or runs
/// where the beads are ready now. `None`: the Redo is one of the design's own steps.
pub(crate) fn redo(app: &mut SolveApp) -> Option<Result<Value, String>> {
    if !can_redo(app) || drawing_takes(app, "edit.redo", &Value::Object(Default::default())) {
        return None;
    }
    let mut undone = take_undone(app);
    let (again, _) = undone.pop()?;
    let answer = if let Some(rule) = again.rule {
        rule.redo(app, again.params)
    } else if waits(&again.id) {
        app.run(&again.id, again.params)
    } else {
        app.run_heavy(&again.id, again.params)
    };
    if let Some(dropped) = again.dropped {
        crate::weld_drag::show_again(app, &answer, dropped);
    }
    put_undone(app, undone);
    Some(answer)
}

/// The commands taken back, each with whether it fits the design now, for [`put_undone`] once a command asked for
/// before them ran: that one ends none of them. An Undo or Redo of the design does, until it is reversed.
pub(crate) fn take_undone(app: &mut SolveApp) -> Vec<(Undone, bool)> {
    let undone = std::mem::take(&mut app.weld_undone);
    if undone.is_empty() {
        return Vec::new();
    }
    let next = app.deferred.as_ref().map(|job| job.command.0.as_str()).into_iter().chain(app.deferred_queue.first().map(|(id, ..)| id.as_str()));
    let history = next.into_iter().any(|id| matches!(id, "edit.undo" | "edit.redo"));
    let with_fit = |undone: Undone| {
        let fitted = !history && fits(app, &undone);
        (undone, fitted)
    };
    undone.into_iter().map(with_fit).collect()
}

/// Keep `undone` again ([`take_undone`]), those that fitted for the design as it is now.
pub(crate) fn put_undone(app: &mut SolveApp, undone: Vec<(Undone, bool)>) {
    let (steps, doc) = (steps(app), app.session.doc.clone());
    let now = |(undone, fitted): (Undone, bool)| if fitted { Undone { steps, doc: doc.clone(), ..undone } } else { undone };
    let mut kept: Vec<Undone> = undone.into_iter().map(now).collect();
    kept.append(&mut app.weld_undone);
    app.weld_undone = kept;
}

/// Whether something asked for in any tab is still to come. (Not an OK held in a tab not shown: only its dialog can go on
/// with it. Save All leaves that design out and says so.)
fn any_waits(app: &SolveApp) -> bool {
    pending(app) || app.docs.background_slots().any(|slot| slot.jobs.pending())
}

/// Whether a command in any tab waits for a weld's bead.
fn any_for_weld(app: &SolveApp) -> bool {
    waiting(app) || app.docs.background_slots().any(|slot| slot.jobs.weld_wait.is_some())
}

/// Whether Save All waits: for the moves of every tab, which the files would lack. The status line says so.
pub(crate) fn save_all_behind(app: &mut SolveApp) -> bool {
    let behind = may_wait(app) && any_waits(app);
    if behind {
        app.save_all_waits = true;
        if any_for_weld(app) {
            app.set_localized_status(tr!("ui.weld.ok_waits").to_string(), false);
        }
    }
    behind
}

/// What the row of a waiting Save All says in the operations panel: the weld waited for in the first such tab, if any.
pub(crate) fn save_all_reason(app: &SolveApp) -> Option<String> {
    if !any_for_weld(app) {
        return None;
    }
    let behind = || app.docs.background_slots().find(|slot| slot.jobs.weld_wait.is_some()).map(|slot| &slot.session);
    let session = if waiting(app) { Some(&app.session) } else { behind() };
    let weld = session.and_then(solidcraft_engine::Session::weld_awaited).unwrap_or_else(|| tr!("ui.weld.a_weld").to_string());
    Some(tr!("ui.weld.waits_for", weld = &weld))
}

/// Each frame while Save All waits: the moves waiting in tabs not shown are done as their beads are ready, each tab
/// brought in for that as one with a window of its own is, and then everything is saved.
pub(crate) fn tick_save_all(app: &mut SolveApp, ctx: &egui::Context) {
    if !app.save_all_waits {
        return;
    }
    // (a save, a file operation or a question about closing a tab goes first: it names the tab shown. So does a feature
    // being computed, or a part being dragged: it is the shown tab's)
    let computing = app.applying.is_some() || app.weld_ahead.dragging();
    let busy = app.file_picker_busy() || app.file_load_holds() || app.docs.save_prompt_busy() || computing;
    if !busy {
        let shown = app.docs.active_tab();
        let tabs: Vec<u64> = app.docs.background_slots().filter(|slot| slot.jobs.pending()).map(|slot| slot.tab).collect();
        for tab in tabs {
            // (only once its first command can go on: bringing it in lets go of what is half picked in the tab shown)
            if !app.docs.slot_for_tab_mut(tab).is_some_and(|slot| slot.jobs.can_go_on(&slot.session)) {
                continue;
            }
            let (home, picked) = (app.home.open, app.tree.picked_components.clone());
            if crate::documents::select_tab(app, tab) {
                // (a save of its own waiting there is Save All's now: done here its file would be asked for over the tab
                // shown, and that one written to it)
                drop_saves(app);
                if computes(app) {
                    app.poll_deferred(ctx);
                } else {
                    settle(app);
                }
                crate::documents::select_tab(app, shown);
            }
            app.home.open = home;
            app.tree.picked_components = picked;
        }
    }
    // (a move that failed ends the wait, `failed`)
    if app.save_all_waits && !busy && !any_waits(app) && !app.file_picker_busy() {
        app.save_all_waits = false;
        crate::save_job::start_all(app);
    } else if app.save_all_waits {
        ctx.request_repaint_after(std::time::Duration::from_millis(60));
    }
}

/// Whether the first command of the queue still waits: for its beads, or for what refuses every command meanwhile or
/// was asked for before it (a file operation, a dialog's OK). A save waits for all that is [`still_comes`].
pub(crate) fn holds(app: &SolveApp) -> bool {
    let Some((id, ..)) = app.deferred_queue.first().filter(|(id, ..)| waiting(app) || is_save(id)) else { return false };
    app.weld_ahead.dragging()
        || app.applying.is_some()
        || app.saving.is_some()
        || app.file_picker.is_some()
        || app.file_load_holds()
        || crate::edit_in_place::saving_finish_host(app)
        || if is_save(id) { still_comes(app) } else { needs_beads(app, id) }
}

/// Nothing waits once the queue is empty.
pub(crate) fn settle(app: &mut SolveApp) {
    if app.deferred.is_none() && app.deferred_queue.is_empty() {
        app.weld_wait = None;
    }
}
