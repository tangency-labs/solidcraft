//! Pasting components as independent copies, and what was copied in another design, computed off
//! the window thread (#35940). A copy of a large assembly evaluates every copied feature and
//! checks every copied body against its original: most of a minute for four hundred parts, during
//! which the window did not answer.
//!
//! The paste runs whole on a copy of the design, as Break Link does ([`crate::deferred`]), with a
//! row in the operations panel that counts what is done and has a Cancel. Cancel, or a paste that
//! fails, leaves the design as it was. Several components pasted at once are a paste each, in
//! order, and an undo step each, as before.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::{ForeignCopy, Sel};

use crate::SolveApp;

/// Paste copied components as independent copies in this design.
pub(crate) const HERE: &str = "component.paste_new";
/// Paste what another design copied.
pub(crate) const FROM_DESIGN: &str = "component.paste_from_design";

/// One Paste whose copies compute, or wait their turn.
pub(crate) struct Paste {
    /// The operations still to come ([`crate::operations::serial`]), in order.
    waiting: Vec<u64>,
    what: What,
    /// The placement pasted into.
    into: Vec<u64>,
    /// What is pasted so far.
    made: Vec<Sel>,
    /// What a copy leaves behind (a joint to a part not copied, an image): said with the paste.
    notices: Vec<String>,
    /// The browser group the pasted bodies go into, as `browser.move` takes it.
    group: Option<Value>,
}

enum What {
    /// Components of this design: the name of each still to come, with its operation, and the names
    /// of those pasted. One that is cancelled alone goes from the first without coming to the second.
    Here { coming: Vec<(u64, String)>, pasted: Vec<String> },
    /// What another design copied: its own copy of it, as another may be copied meanwhile.
    Foreign(Arc<ForeignCopy>),
}

/// Whether `id` is a paste this module runs.
pub(crate) fn runs(id: &str) -> bool {
    id == HERE || id == FROM_DESIGN
}

/// Paste independent copies of components of this design: `asked`, the parameters of each
/// `component.paste_new`, into the placement `into`. False when the first of them failed at once.
pub(crate) fn components(app: &mut SolveApp, asked: Vec<Value>, names: Vec<String>, into: Vec<u64>) -> bool {
    let asked: Vec<(u64, Value)> = asked.into_iter().map(|params| (crate::operations::serial(), params)).collect();
    let coming = asked.iter().map(|(serial, _)| *serial).zip(names).collect();
    start(app, HERE, asked, What::Here { coming, pasted: Vec::new() }, into)
}

/// Paste what another design copied with the parameters `params`, into the placement `into`.
/// False when it failed at once.
pub(crate) fn foreign(app: &mut SolveApp, copy: Arc<ForeignCopy>, params: Value, into: Vec<u64>) -> bool {
    start(app, FROM_DESIGN, vec![(crate::operations::serial(), params)], What::Foreign(copy), into)
}

fn start(app: &mut SolveApp, id: &str, asked: Vec<(u64, Value)>, what: What, into: Vec<u64>) -> bool {
    forget_dropped(app);
    let waiting = asked.iter().map(|(serial, _)| *serial).collect();
    app.pastes.push(Paste { waiting, what, into, made: Vec::new(), notices: Vec::new(), group: None });
    // The window waits a moment for the first copy alone. A small part is done within that moment, and
    // waited for one after another, 240 of them held the window for 11 s.
    let wait = app.apply_off_thread;
    let mut whole = true;
    for (serial, params) in asked {
        let result = app.run_heavy_as(id, params, serial);
        app.apply_off_thread = wait.map(|_| std::time::Duration::ZERO);
        if !app.heavy_waiting(serial) {
            finished(app, serial, &result);
            if result.is_err() {
                whole = false;
                break;
            }
        }
    }
    app.apply_off_thread = wait;
    whole
}

/// Runs a command that waited its turn, or runs again for a design changed meanwhile. The window
/// waits for no copy of a paste then, as for those after the first in [`start`].
pub(crate) fn run_waiting(app: &mut SolveApp, id: &str, params: Value, serial: u64) -> Result<Value, String> {
    let wait = app.apply_off_thread;
    if at(app, serial).is_some() {
        app.apply_off_thread = wait.map(|_| std::time::Duration::ZERO);
    }
    let result = app.run_heavy_as(id, params, serial);
    app.apply_off_thread = wait;
    result
}

/// Which paste the operation `serial` belongs to.
fn at(app: &SolveApp, serial: u64) -> Option<usize> {
    app.pastes.iter().position(|paste| paste.waiting.contains(&serial))
}

/// Before the operation `serial` starts, or starts again for a design changed meanwhile: what it
/// pastes is what was copied when it was asked for.
pub(crate) fn prepare(app: &mut SolveApp, serial: u64) {
    if let Some(Paste { what: What::Foreign(copy), .. }) = at(app, serial).and_then(|at| app.pastes.get(at)) {
        app.session.foreign_copy = Some(copy.clone());
    }
}

/// The operation of the paste asked for last, when one computes.
pub(crate) fn latest(app: &SolveApp) -> Option<u64> {
    app.pastes.last()?.waiting.last().copied()
}

/// Put the bodies of the paste asked for since `before` ([`latest`] then) into a browser group once
/// they are there: `params` is that `browser.move` without its `items`. False when it computes
/// nothing: they are there.
pub(crate) fn then_group(app: &mut SolveApp, before: Option<u64>, params: Value) -> bool {
    if latest(app) == before {
        return false;
    }
    let Some(paste) = app.pastes.last_mut() else { return false };
    paste.group = Some(params);
    true
}

/// The operation `serial` ran: the next copy goes on, or the paste is said and selected.
pub(crate) fn finished(app: &mut SolveApp, serial: u64, result: &Result<Value, String>) {
    let Some(at) = at(app, serial) else { return };
    let mut paste = app.pastes.remove(at);
    let Ok(out) = result else {
        // It has said why. Those after it are not pasted; those before it stay, and are selected and
        // named after the reason.
        app.deferred_queue.retain(|(_, _, queued)| !paste.waiting.contains(queued));
        if !paste.made.is_empty() {
            let why = app.status.as_ref().filter(|(_, _, error)| *error).map(|(why, ..)| why.trim_end_matches('.').to_string());
            let (done, _) = paste.report(app);
            let done = crate::i18n::tr_diagnostic(&done);
            app.set_localized_status(why.map_or(done.clone(), |why| format!("{why}. {done}")), true);
        }
        return;
    };
    paste.waiting.retain(|waiting| *waiting != serial);
    if let What::Here { coming, pasted } = &mut paste.what {
        pasted.extend(coming.extract_if(.., |(of, _)| *of == serial).map(|(_, name)| name));
    }
    paste.take(app, out);
    if paste.waiting.is_empty() {
        let (done, error) = paste.report(app);
        app.set_status(done, error);
    } else {
        app.pastes.insert(at, paste);
    }
}

/// A paste whose computation was dropped (Cancel) says nothing more; what it pasted before stays.
pub(crate) fn forget_dropped(app: &mut SolveApp) {
    for mut paste in std::mem::take(&mut app.pastes) {
        paste.waiting.retain(|serial| app.heavy_waiting(*serial));
        if !paste.waiting.is_empty() {
            app.pastes.push(paste);
        }
    }
}

impl Paste {
    /// What one copy's reply says it made.
    fn take(&mut self, app: &mut SolveApp, out: &Value) {
        let strings = |key: &str| out.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str);
        for notice in strings("notices") {
            if !self.notices.iter().any(|said| said == notice) {
                self.notices.push(notice.to_string());
            }
        }
        let mut placements: Vec<Vec<u64>> = Vec::new();
        placements.extend(out.get("occurrence").and_then(Value::as_u64).map(|id| self.into.iter().copied().chain([id]).collect()));
        for path in out.get("paths").and_then(Value::as_array).into_iter().flatten() {
            placements.push(path.as_array().into_iter().flatten().filter_map(Value::as_u64).collect());
        }
        for path in placements {
            // Pasted components arrive folded.
            crate::browser::close_placement(app, &path);
            self.made.push(Sel::Occurrence { path });
        }
        if matches!(self.what, What::Foreign(_)) {
            self.made.extend(strings("bodies").map(|name| Sel::Body { name: name.to_string() }));
        }
    }

    /// Select what was pasted. What to say of it, and whether that is an error.
    fn report(self, app: &mut SolveApp) -> (String, bool) {
        let bodies: Vec<&str> = self.made.iter().filter_map(|made| if let Sel::Body { name } = made { Some(name.as_str()) } else { None }).collect();
        let done = match &self.what {
            What::Here { pasted, .. } => format!("Pasted a new copy of {}", pasted.join(", ")),
            What::Foreign(copy) if bodies.is_empty() => format!("Pasted independent copies of the components copied in {}", copy.design),
            What::Foreign(_) => format!("Pasted {} as imported bodies (without their history)", bodies.join(", ")),
        };
        if app.session.selection != self.made {
            let _ = app.run("select.set", json!({ "items": self.made }));
        }
        if let Some(mut group) = self.group.filter(|_| !bodies.is_empty()) {
            group["items"] = json!(bodies);
            if let Err(why) = app.run("browser.move", group) {
                // The group went while the paste computed: the bodies are in, outside it.
                return (format!("{done}, but not into the group: {}", crate::friendly_error("browser.move", &why)), true);
            }
        }
        (if self.notices.is_empty() { done } else { format!("{done}. {}", self.notices.join("; ")) }, false)
    }
}
