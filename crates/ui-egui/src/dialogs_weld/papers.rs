//! Reads the user's own weld papers for the open Weld panel off the window thread
//! ([`solidcraft_engine::cmd::weld_papers`]), gives the weld the procedure picked there, and has the
//! design take its copy of it with the weld. For one who keeps none there is nothing to read: one look
//! for the library's file as the panel opens.
use super::{Slot, off_thread, request, take};
use crate::SolveApp;
use crate::agent_chat::{UndoMark, merge_undo};
use crate::dialogs::{Dialog, Kind};
use serde_json::{Value, json};
use solidcraft_engine::cmd::weld_papers::WeldPapers;
use solidcraft_engine::doc::Document;
use std::sync::{Arc, Weak};

/// What is being read for the panel.
#[derive(Clone, Default)]
pub(super) struct Reading {
    /// The user has a library, looked for once.
    library: Option<bool>,
    /// The design and the request the papers were asked for last, and whether that was a weld.
    asked: Option<(Weak<Document>, String, bool)>,
    job: Option<Slot<WeldPapers>>,
}

impl std::fmt::Debug for Reading {
    /// Nothing of it: a problem report prints the open dialog, and what was read holds data about people.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reading").finish_non_exhaustive()
    }
}

/// Whether a picture of the window is asked for, by the Assistant, a problem report or a markup, and has not
/// come yet. Each comes from [`SolveApp::shots`] and shows a frame drawn after it was asked for.
fn pictured(app: &SolveApp) -> bool {
    !app.shots.queued.is_empty() || !app.shots.pending.is_empty() || crate::issue_report::pending(app) || crate::review_pins::pending(app)
}

/// Keep the panel's papers those of the weld it describes, and give it the procedure picked. Whether to
/// look again soon.
pub(super) fn read(app: &SolveApp, d: &mut Dialog) -> bool {
    let Kind::Weld(state) = &mut d.kind else { return false };
    state.panel.papers.pictured = pictured(app);
    let library = *state.papers.library.get_or_insert_with(|| app.session.keeps_weld_library());
    if !library && app.session.doc.weld_procedures.is_empty() {
        state.panel.papers.offered = None;
        return false;
    }
    let Ok(p) = request(d) else { return false };
    let Kind::Weld(state) = &mut d.kind else { return false };
    let (reading, key) = (&mut state.papers, p.to_string());
    let current = |asked: &(Weak<Document>, String, bool)| asked.0.as_ptr() == Arc::as_ptr(&app.session.doc) && asked.1 == key;
    if reading.job.is_none() && !reading.asked.as_ref().is_some_and(current) {
        let plan = app.session.weld_papers_plan(&p).ok();
        reading.asked = Some((Arc::downgrade(&app.session.doc), key.clone(), plan.is_some()));
        reading.job = plan.map(|plan| off_thread(move || plan.read()));
    }
    // (read before the result: a thread that has ended leaves its slot to this panel alone)
    let ended = reading.job.as_ref().is_some_and(|slot| Arc::strong_count(slot) == 1);
    let done = reading.job.as_ref().and_then(take);
    if ended || done.is_some() {
        reading.job = None;
        // (it broke off with no answer: said, and read again after the next change)
        let papers = done.unwrap_or_else(|| WeldPapers { unread: Some(tr!("ui.weld.papers.broke_off").to_owned()), ..Default::default() });
        state.panel.papers.offered = Some(Arc::new(papers)).filter(|papers| !papers.is_empty());
    }
    match &reading.asked {
        _ if reading.job.is_some() => true,
        // (no weld yet, a size half typed say: what was read last stays)
        Some((.., false)) => false,
        Some(asked) if current(asked) => state.panel.take_procedure(),
        _ => true,
    }
}

/// Run `command` with `p` for the panel of `d`. A weld saved with a procedure picked in the panel gives
/// the design its copy of that, in the same undo step.
pub(super) fn run(app: &mut SolveApp, d: &Dialog, command: &str, p: Value) -> Result<Value, String> {
    let Kind::Weld(state) = &d.kind else { return app.run(command, p) };
    if state.panel.papers.wanted.is_some() {
        // (no papers are read for a weld that cannot be made: what is wrong with it is told)
        let wrong = if command == "weld.create" { app.session.weld_papers_plan(&p).err() } else { None };
        return Err(wrong.unwrap_or_else(|| tr!("ui.weld.papers.reading").to_owned()));
    }
    let Some(copy) = state.panel.procedure_to_copy().filter(|_| command == "weld.create") else { return app.run(command, p) };
    let (start_doc, start) = (app.session.doc.clone(), UndoMark::of(&app.session.undo));
    let made = app.run(command, p)?;
    let label = app.session.undo.last().map(|step| step.label.clone()).unwrap_or_default();
    match app.run("weld.procedure.set", json!({ "procedure": copy.procedure, "origin": copy.origin })) {
        Ok(_) => {
            merge_undo(&mut app.session.undo, &start_doc, &start, &label);
        }
        // (a design full of procedures: the weld is made, and the panel goes on telling that the design
        // has no copy)
        Err(why) => app.set_status(why, true),
    }
    Ok(made)
}

#[cfg(test)]
#[path = "papers_tests.rs"]
mod tests;
