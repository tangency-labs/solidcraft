//! Pasting components as independent copies, what was copied in another design, and copied features
//! (#43814), computed off the window thread (#35940). A copy of a large assembly evaluates every copied feature and
//! checks every copied body against its original: most of a minute for four hundred parts, during
//! which the window did not answer.
//!
//! The paste runs whole on a copy of the design, as Break Link does ([`crate::deferred`]), with a
//! row in the operations panel that counts what is done and has a Cancel. Cancel, or a copy that
//! fails, leaves nothing half pasted. Several components pasted at once are a copy each, in
//! order, and an undo step each, as before: those that are in by then stay, and are named. Each copies the component as it is when that copy is
//! made: what is edited in a sketch opened between two of them is in the later ones.

use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_engine::{CopiedFeatures, ForeignCopy, Sel};

use crate::SolveApp;

/// Paste copied components as independent copies in this design.
pub(crate) const HERE: &str = "component.paste_new";
/// Paste what another design copied.
pub(crate) const FROM_DESIGN: &str = "component.paste_from_design";
/// Paste copied features at the history marker (#43814). It selects nothing.
pub(crate) const FEATURES: &str = "timeline.paste";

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
    /// The browser group the pasted bodies or sketches go into, as `browser.move` takes it.
    group: Option<Value>,
}

enum What {
    /// Components of this design: the name of each still to come, with its operation, and the names
    /// of those pasted. One that is cancelled alone goes from the first without coming to the second.
    Here { coming: Vec<(u64, String)>, pasted: Vec<String> },
    /// What another design copied: its own copy of it, as another may be copied meanwhile.
    Foreign(Arc<ForeignCopy>),
    /// Features: what this design had copied and what another had, as another copy may be made
    /// meanwhile.
    Features { copied: Box<CopiedFeatures>, foreign: Option<Arc<ForeignCopy>> },
}

/// Whether `id` is a paste this module runs.
pub(crate) fn runs(id: &str) -> bool {
    selects(id) || id == FEATURES
}

/// Whether the paste `id` selects what it pasted, whatever was picked before.
pub(crate) fn selects(id: &str) -> bool {
    id == HERE || id == FROM_DESIGN
}

/// How long a worker goes on with the copies that wait behind the one it computes. A design copy, a
/// thread and a frame for each made a paste of 240 small parts take 1.6 times as long as one run on
/// the window thread; a large copy is past this by itself, and lands alone (#42177 review). A Cancel
/// loses no more than this of small ones. A test asks for a minute, so that a busy machine leaves none
/// of its copies out.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const TOGETHER: std::time::Duration = std::time::Duration::from_secs(if cfg!(test) { 60 } else { 1 });

/// The copies that wait right behind the paste `serial`, which its worker goes on with: their
/// operations and parameters. Only those of components of this design: what another design copied is
/// put in place for each paste ([`prepare`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn ahead(app: &SolveApp, id: &str, serial: u64) -> impl Iterator<Item = (u64, Value)> {
    let queued = app.deferred_queue.iter().filter(move |_| id == HERE);
    queued.take_while(move |(next, _, asked)| next == HERE && *asked > serial).map(|(_, params, asked)| (*asked, params.clone()))
}

/// Whether the copies `ahead` still wait, in the order they were computed in.
pub(crate) fn still_ahead(app: &SolveApp, ahead: &[u64]) -> bool {
    app.deferred_queue.len() >= ahead.len() && app.deferred_queue.iter().zip(ahead).all(|((_, _, queued), ahead)| queued == ahead)
}

/// Paste independent copies of components of this design: `asked`, the parameters of each
/// `component.paste_new`, into the placement `into`. False when the first of them failed at once.
pub(crate) fn components(app: &mut SolveApp, asked: Vec<Value>, names: Vec<String>, into: Vec<u64>) -> bool {
    let asked: Vec<(u64, Value)> = asked.into_iter().map(|params| (crate::operations::serial(), params)).collect();
    let coming = asked.iter().map(|(serial, _)| *serial).zip(names).collect();
    start(app, HERE, asked, What::Here { coming, pasted: Vec::new() }, into, None)
}

/// Paste what another design copied with the parameters `params`, into the placement `into`.
/// False when it failed at once.
pub(crate) fn foreign(app: &mut SolveApp, copy: Arc<ForeignCopy>, params: Value, into: Vec<u64>) -> bool {
    start(app, FROM_DESIGN, vec![(crate::operations::serial(), params)], What::Foreign(copy), into, None)
}

/// Paste copied features with the parameters `params`: those `foreign` copied in another design, or
/// this design's. The pasted sketches go into `group` ([`Paste::group`]). False when it failed at once.
pub(crate) fn features(app: &mut SolveApp, foreign: Option<Arc<ForeignCopy>>, params: Value, group: Option<Value>) -> bool {
    let copied = Box::new(app.session.copied_features());
    start(app, FEATURES, vec![(crate::operations::serial(), params)], What::Features { copied, foreign }, Vec::new(), group)
}

fn start(app: &mut SolveApp, id: &str, asked: Vec<(u64, Value)>, what: What, into: Vec<u64>, group: Option<Value>) -> bool {
    forget_dropped(app);
    let waiting = asked.iter().map(|(serial, _)| *serial).collect();
    app.pastes.push(Paste { waiting, what, into, made: Vec::new(), notices: Vec::new(), group });
    // The window waits a moment for the first copy alone. A small part is done within that moment, and
    // waited for one after another, 240 of them held the window for 11 s. Those that wait their turn
    // are waited for as any command is, those done within that moment together in one frame
    // ([`SolveApp::poll_deferred`]), so the window draws and answers between them, and a small one is
    // in at once instead of when it is next looked for.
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

/// Which paste the operation `serial` belongs to.
fn at(app: &SolveApp, serial: u64) -> Option<usize> {
    app.pastes.iter().position(|paste| paste.waiting.contains(&serial))
}

/// Before the operation `serial` starts, or starts again for a design changed meanwhile: what it
/// pastes is what was copied when it was asked for. The features this design has copied by now, to
/// put back once it has started: the next Paste pastes those.
pub(crate) fn prepare(app: &mut SolveApp, serial: u64) -> Option<CopiedFeatures> {
    match &at(app, serial).and_then(|at| app.pastes.get(at))?.what {
        What::Here { .. } => None,
        What::Foreign(copy) => {
            app.session.foreign_copy = Some(copy.clone());
            None
        }
        What::Features { copied, foreign } => {
            if foreign.is_some() {
                app.session.foreign_copy.clone_from(foreign);
            }
            Some(app.session.replace_copied_features((**copied).clone()))
        }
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
    if matches!(paste.what, What::Features { .. }) {
        // What it left out is said already, as after any other command.
        if let Some(group) = paste.group {
            sketches_into_group(app, out, group);
        }
        return;
    }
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

/// The sketches among the features pasted (`out`, the command's reply) go into the browser group.
fn sketches_into_group(app: &mut SolveApp, out: &Value, mut group: Value) {
    let pasted = out.get("pasted").and_then(Value::as_array).into_iter().flatten().filter_map(|made| made.get("id").and_then(Value::as_u64));
    let sketches: Vec<_> = pasted
        .filter_map(|id| app.session.doc.feature(id))
        .filter(|made| matches!(made.kind, solidcraft_engine::doc::FeatureKind::Sketch { .. }))
        .map(|made| (made.id.to_string(), made.name.clone()))
        .collect();
    if sketches.is_empty() {
        return;
    }
    let (ids, names): (Vec<String>, Vec<String>) = sketches.into_iter().unzip();
    group["items"] = json!(ids);
    if let Err(why) = app.run("browser.move", group) {
        // The group went while the paste computed: the sketches are in, outside it.
        let said = not_into_group(&format!("Pasted {}", names.join(", ")), &why);
        app.set_status(said, true);
    }
}

/// `done`, but not into the browser group, and `why`.
fn not_into_group(done: &str, why: &str) -> String {
    let done = crate::i18n::tr_diagnostic(done);
    let why = crate::friendly_error("browser.move", why);
    tr!("clipboard.not_into_group", done = &done, why = &why)
}

/// Forget the pastes whose computation was dropped (Cancel), and say what [`dropped`] has to say.
pub(crate) fn forget_dropped(app: &mut SolveApp) {
    if let Some(left) = dropped(app) {
        app.set_localized_status(left, false);
    }
}

/// Forget the pastes whose computation was dropped (Cancel). What such a paste put in before stays:
/// what is in, and what it left behind (a joint to a part not copied), for the caller to say. Pinned by `a_paste_cancelled_midway_says_what_its_copy_left_behind`.
pub(crate) fn dropped(app: &mut SolveApp) -> Option<String> {
    let mut left = Vec::new();
    for mut paste in std::mem::take(&mut app.pastes) {
        paste.waiting.retain(|serial| app.heavy_waiting(*serial));
        if !paste.waiting.is_empty() {
            app.pastes.push(paste);
        } else if !paste.made.is_empty() {
            left.push(crate::i18n::tr_diagnostic(&paste.said()));
        }
    }
    (!left.is_empty()).then(|| left.join(". "))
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

    /// The names of the bodies pasted.
    fn bodies(&self) -> Vec<&str> {
        self.made.iter().filter_map(|made| if let Sel::Body { name } = made { Some(name.as_str()) } else { None }).collect()
    }

    /// What is pasted, in words.
    fn done(&self) -> String {
        match &self.what {
            What::Here { pasted, .. } => format!("Pasted a new copy of {}", pasted.join(", ")),
            What::Foreign(copy) => {
                let bodies = self.bodies();
                let mut done = Vec::new();
                if !bodies.is_empty() {
                    done.push(format!("Pasted {} as imported bodies (without their history)", bodies.join(", ")));
                }
                if bodies.is_empty() || !copy.placed.is_empty() {
                    done.push(format!("Pasted independent copies of the components copied in {}", copy.design));
                }
                done.join(". ")
            }
            // Said by the command itself.
            What::Features { .. } => String::new(),
        }
    }

    /// [`Self::done`], and what the copies left behind.
    fn said(&self) -> String {
        let done = self.done();
        if self.notices.is_empty() { done } else { format!("{done}. {}", self.notices.join("; ")) }
    }

    /// Select what was pasted. What to say of it, and whether that is an error.
    fn report(mut self, app: &mut SolveApp) -> (String, bool) {
        // One taken out again while a later one computed is not there to select, and the picks of a
        // sheet that has the focus stay (#42177 review).
        let made = app.session.surviving_picks(&self.made);
        if !made.is_empty() && app.session.selection != made && !crate::drawing_workspace::selection_is_drawings(app) {
            let _ = app.run("select.set", json!({ "items": made }));
        }
        let group = self.group.take();
        let bodies = self.bodies();
        if let Some(mut group) = group.filter(|_| !bodies.is_empty()) {
            group["items"] = json!(bodies);
            if let Err(why) = app.run("browser.move", group) {
                // The group went while the paste computed: the bodies are in, outside it.
                return (not_into_group(&self.done(), &why), true);
            }
        }
        (self.said(), false)
    }
}
