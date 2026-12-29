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
use solidcraft_engine::doc::Mat;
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
    /// The components of this design still to be pasted, by name and operation.
    names: Vec<(u64, String)>,
    /// Where each original stood when its copy was put somewhere with a click, by operation and path:
    /// the copy is moved from the original, so it would land elsewhere once that one has moved.
    placed_from: Vec<(u64, Vec<u64>, Mat)>,
    /// The names of those pasted so far: one cancelled is not said to be there.
    pasted: Vec<String>,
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
    /// Components of this design.
    Here,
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
    start(app, HERE, asked, What::Here, names, into)
}

/// Paste what another design copied with the parameters `params`, into the placement `into`.
/// False when it failed at once.
pub(crate) fn foreign(app: &mut SolveApp, copy: Arc<ForeignCopy>, params: Value, into: Vec<u64>) -> bool {
    start(app, FROM_DESIGN, vec![params], What::Foreign(copy), Vec::new(), into)
}

fn start(app: &mut SolveApp, id: &str, asked: Vec<Value>, what: What, names: Vec<String>, into: Vec<u64>) -> bool {
    forget_dropped(app);
    let asked: Vec<(u64, Value)> = asked.into_iter().map(|params| (crate::operations::serial(), params)).collect();
    let waiting: Vec<u64> = asked.iter().map(|(serial, _)| *serial).collect();
    let names = waiting.iter().copied().zip(names).collect();
    let placed_from = asked.iter().filter(|(_, params)| params.get("translate").is_some()).filter_map(|(serial, params)| {
        let path: Vec<u64> = params.get("path")?.as_array()?.iter().filter_map(Value::as_u64).collect();
        let world = app.session.occurrence_placement(&path).ok()?.world;
        Some((*serial, path, world))
    });
    let placed_from = placed_from.collect();
    app.pastes.push(Paste { waiting, what, names, placed_from, pasted: Vec::new(), into, made: Vec::new(), notices: Vec::new(), group: None });
    for (serial, params) in asked {
        let result = app.run_heavy_as(id, params, serial);
        if !app.heavy_waiting(serial) {
            finished(app, serial, &result);
            if result.is_err() {
                return false;
            }
        }
    }
    true
}

/// Which paste the operation `serial` belongs to.
fn at(app: &SolveApp, serial: u64) -> Option<usize> {
    app.pastes.iter().position(|paste| paste.waiting.contains(&serial))
}

/// Before the operation `serial` starts, or starts again for a design changed meanwhile: what it
/// pastes is what was copied when it was asked for. Refused where its original has moved since the
/// click that placed it: it would not come where it was shown.
pub(crate) fn prepare(app: &mut SolveApp, serial: u64) -> Result<(), String> {
    let Some(paste) = at(app, serial).and_then(|at| app.pastes.get(at)) else { return Ok(()) };
    let moved = paste.placed_from.iter().filter(|(of, _, _)| *of == serial).any(|(_, path, was)| {
        // One that is gone is refused by the command itself.
        let now = app.session.occurrence_placement(path).ok();
        now.is_some_and(|now| now.world.iter().flatten().zip(was.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-9))
    });
    if moved {
        let why = tr!(app, "clipboard.original_moved").to_string();
        app.set_status(why.clone(), true);
        return Err(why);
    }
    if let What::Foreign(copy) = &paste.what {
        app.session.foreign_copy = Some(copy.clone());
    }
    Ok(())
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
    let out = match result {
        Ok(out) => out,
        Err(why) => {
            // It has said why. Those after it are not pasted; those before it stay, and are selected
            // and said with the reason.
            app.deferred_queue.retain(|(_, _, queued)| !paste.waiting.contains(queued));
            if !paste.made.is_empty() {
                let id = if matches!(paste.what, What::Here) { HERE } else { FROM_DESIGN };
                paste.report(app, Some(&crate::friendly_error(id, why)));
            }
            return;
        }
    };
    paste.waiting.retain(|waiting| *waiting != serial);
    paste.pasted.extend(paste.names.iter().filter(|(of, _)| *of == serial).map(|(_, name)| name.clone()));
    paste.take(app, out);
    if paste.waiting.is_empty() {
        paste.report(app, None);
    } else {
        app.pastes.insert(at, paste);
    }
}

/// A paste whose last computation was dropped (Cancel) ends: what it pasted before stays, and is
/// selected and said. With nothing pasted it says nothing.
pub(crate) fn forget_dropped(app: &mut SolveApp) {
    for mut paste in std::mem::take(&mut app.pastes) {
        paste.waiting.retain(|serial| app.heavy_waiting(*serial));
        if !paste.waiting.is_empty() {
            app.pastes.push(paste);
        } else if !paste.made.is_empty() {
            paste.report(app, None);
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

    /// Select what was pasted and say it, with what kept the next copy out where one `failed`.
    fn report(mut self, app: &mut SolveApp, failed: Option<&str>) {
        let bodies: Vec<&str> = self.made.iter().filter_map(|made| if let Sel::Body { name } = made { Some(name.as_str()) } else { None }).collect();
        let done = match &self.what {
            What::Here => format!("Pasted a new copy of {}", self.pasted.join(", ")),
            What::Foreign(copy) if bodies.is_empty() => format!("Pasted independent copies of the components copied in {}", copy.design),
            What::Foreign(_) => format!("Pasted {} as imported bodies (without their history)", bodies.join(", ")),
        };
        if app.session.selection != self.made {
            let _ = app.run("select.set", json!({ "items": self.made }));
        }
        if let Some(mut group) = self.group.take().filter(|_| !bodies.is_empty()) {
            group["items"] = json!(bodies);
            // The group may be gone by now: the bodies are there all the same, outside it.
            if let Err(why) = app.run("browser.move", group) {
                self.notices.push(format!("They are not in the group: {why}"));
            }
        }
        let said: Vec<&str> = failed.into_iter().chain([done.as_str()]).collect();
        let said = said.join(". ");
        app.set_status(if self.notices.is_empty() { said } else { format!("{said}. {}", self.notices.join("; ")) }, failed.is_some());
    }
}
