//! The operation a feature window chooses by itself, from what its material does (#6901):
//!
//! - New Body when the material, joined, would be a separate piece of the body (or there is no
//!   shown body to join), Join when it makes one body with what it touches, and, for Revolve and
//!   the Box, Cylinder, Sphere and Torus, Cut when it lies inside a body. Extrude keeps its own
//!   Cut ([`crate::smart_extrude`]). Pipe, Thicken and Boundary Fill don't choose.
//! - What the material does is found by running the Join on a copy of the design, off the window
//!   thread ([`OpCheck`]), so the choice is what OK makes.
//! - The choice changes only when a finished check says so: no guess in between.
//! - An operation picked by hand stays for good, whatever a check still running says; OK runs
//!   what the window shows, and while the window still chooses, waits for its check.
//! - A feature being edited keeps its operation.
//! - With Preferences › Design › "Choose the operation automatically" off (`auto_operation`), no
//!   window chooses: each keeps the operation it opens with, Extrude its own Join or Cut.
//! - A Join the window does not choose (picked by hand, or with the preference off) is evaluated
//!   ahead the same way, so OK takes it rather than running the boolean then (T-4536). An edit
//!   is not.
//! - A Cut is evaluated beside its window as well, in a check of its own (`SolveApp::cut_check`), a
//!   new one or an edit: its preview shows only the tool, so this is what tells the window that the
//!   cut leaves a closed cavity (#35111). OK doesn't wait for it, and takes a new cut it has done.
//! - A check for inputs since changed is asked to stop rather than run to its end, and the new
//!   inputs start once they stand still for [`QUIET_MS`] (T-4536). Inputs that change while
//!   nothing runs start at once.
//! - A window with Target Bodies takes the bodies the box shows, hidden or not
//!   ([`crate::dialogs::targets`]). An Emboss with no Target Face takes only shown bodies: when
//!   some bodies are hidden, the window names the shown ones as its `targets` ([`scope_targets`]).

use serde_json::Value;
use solidcraft_engine::Addition;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// Operation indices (see [`OPS`]).
pub const NEW: usize = 0;
pub const JOIN: usize = 1;
pub const CUT: usize = 2;

/// A feature window's own choice of operation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpAuto {
    /// The operation was picked by hand: the window no longer chooses.
    pub manual: bool,
    /// A manual pick may explicitly reselect the current operation.
    picked: bool,
    /// The operation this window last chose (one that differs now was picked by hand).
    set: Option<usize>,
    /// Extrude: the additive operation the last finished check chose, held while the next runs.
    held: Option<usize>,
    /// A check for the current inputs is running.
    pub pending: bool,
    /// OK (with Apply's "again") waits for that check.
    pub ok_waiting: Option<bool>,
}

/// How a window chooses.
#[derive(Clone, Copy)]
struct Rule {
    /// Extrude: its own rule decides Cut; this one only New Body against Join.
    extrude: bool,
    /// Material inside a body is a Cut.
    cut: bool,
}

fn rule(kind: &Kind) -> Option<Rule> {
    match kind {
        Kind::Extrude { .. } => Some(Rule { extrude: true, cut: false }),
        Kind::Revolve { .. } => Some(Rule { extrude: false, cut: true }),
        Kind::Loft { .. } | Kind::Sweep { .. } => Some(Rule { extrude: false, cut: false }),
        Kind::Primitive { cmd, .. } => Some(Rule { extrude: false, cut: *cmd != "solid.coil" }),
        _ => None,
    }
}

fn operation(kind: &mut Kind) -> Option<&mut usize> {
    match kind {
        Kind::Extrude { operation, .. }
        | Kind::Revolve { operation, .. }
        | Kind::Loft { operation, .. }
        | Kind::Sweep { operation, .. }
        | Kind::Primitive { operation, .. } => Some(operation),
        _ => None,
    }
}

/// Preferences › Tools › "Start in New Body" (`new_body_default`, #19870): a new window that
/// chooses its operation opens in New Body instead, and keeps it as if it were picked by hand.
pub fn start_new_body(app: &SolveApp, d: &mut Dialog) {
    if !app.preferences.new_body_default || d.editing.is_some() || rule(&d.kind).is_none() {
        return;
    }
    if let Some(op) = operation(&mut d.kind) {
        *op = NEW;
    }
    if let Kind::Extrude { auto_op, .. } = &mut d.kind {
        *auto_op = false;
    }
    d.op_auto.manual = true;
}

/// What a check found.
#[derive(Default)]
struct Found {
    /// What the material does, when the window chooses by it.
    addition: Option<Addition>,
    /// The Join, when the material joins, or the Cut it evaluated.
    evaluated: Option<solidcraft_engine::Evaluated>,
    /// The bodies that Cut leaves a closed cavity in.
    sealed: Vec<String>,
}

/// How long a window's inputs stand still before their check starts, when they changed while the
/// check of the inputs before them still ran (T-4536): a value typed digit by digit costs one
/// Join, not one per digit. Inputs that change while nothing runs start at once.
const QUIET_MS: f64 = 250.0;

/// How many checks for inputs since changed may still run, asked to stop (T-4536). Beyond them,
/// the next check waits for the running one, as before.
const DETACHED: usize = 2;

/// What a check runs.
#[derive(Clone, Copy)]
enum Check {
    /// The window chooses: what the material does, and the Join when it joins
    /// ([`solidcraft_engine::Ahead::addition`]). `inside`: tell material inside a body.
    Choose { inside: bool },
    /// A Join the window keeps: evaluated ahead for OK.
    Join,
    /// The window's Cut, and the bodies it leaves a closed cavity in (#35111).
    Cut,
}

/// The finished checks and the one running, for the open window.
#[derive(Default)]
pub struct OpCheck {
    /// The running check: its key, commands, the design revision it started on, its result.
    running: Option<(u64, Vec<(String, Value)>, u64, std::sync::mpsc::Receiver<Found>)>,
    /// What stops the running check's evaluation ([`OpCheck::abandon`]).
    progress: Option<std::sync::Arc<solidcraft_engine::doc::progress::Progress>>,
    done: Option<(u64, Option<Addition>)>,
    /// The Join the last check evaluated, with its commands and the design revision: OK of the
    /// same commands takes it rather than computing it again.
    joined: Option<(Vec<(String, Value)>, u64, solidcraft_engine::Evaluated)>,
    /// The bodies the last finished check's Cut leaves a closed cavity in ([`Self::sealed`]).
    sealed: Vec<String>,
    /// The window ([`Dialog::opened`]) and the design revision `sealed` is about ([`cut_ahead`]).
    cut_of: Option<(u64, u64)>,
    /// Checks for inputs since changed, asked to stop: dropped once they end ([`DETACHED`]).
    detached: Vec<std::sync::mpsc::Receiver<Found>>,
    /// Inputs waiting to stand still and when they changed to them (ms), for [`QUIET_MS`].
    inputs: Option<(u64, f64)>,
    /// Inputs are waiting to stand still before their check starts.
    waiting: bool,
    /// Test only: a latch the next check started waits on before it evaluates (that start
    /// takes it), so a test knows the check is still running.
    #[cfg(test)]
    held: Option<std::sync::Arc<Latch>>,
}

/// Test only: closed until [`Latch::open`]; a check started with it held waits there first.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Latch {
    open: std::sync::Mutex<bool>,
    opened: std::sync::Condvar,
}

#[cfg(test)]
impl Latch {
    fn wait(&self) {
        let mut open = self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        while !*open {
            open = self.opened.wait(open).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub(crate) fn open(&self) {
        *self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        self.opened.notify_all();
    }
}

impl OpCheck {
    /// A check is running, or waiting for its inputs to stand still.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.waiting
    }

    /// The window it was for closed, or no longer chooses: stop its check (at the evaluation's
    /// next feature) and forget what the checks found, so nothing waits for a window that is gone.
    pub(crate) fn abandon(&mut self) {
        if let Some(progress) = self.progress.take() {
            progress.cancel();
        }
        self.running = None;
        self.done = None;
        self.joined = None;
        self.sealed.clear();
        self.detached.clear();
        self.inputs = None;
        self.waiting = false;
    }

    /// Stop waiting for the running check, its inputs having changed: it is asked to stop at the
    /// evaluation's next step, and its result is dropped. Not while [`DETACHED`] already run.
    fn detach(&mut self) {
        if self.detached.len() >= DETACHED {
            return;
        }
        if let Some(progress) = self.progress.take() {
            progress.cancel();
        }
        if let Some((_, _, _, rx)) = self.running.take() {
            self.detached.push(rx);
        }
    }

    /// Take in a finished check.
    pub(crate) fn poll(&mut self) {
        // A detached check's result is never used: drop it once it is done.
        self.detached.retain(|rx| matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)));
        let Some((key, _, _, rx)) = &self.running else { return };
        let found = match rx.try_recv() {
            Ok(found) => found,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Found::default(),
        };
        self.done = Some((*key, found.addition));
        self.sealed = found.sealed;
        self.progress = None;
        if let Some((_, cmds, revision, _)) = self.running.take() {
            self.joined = found.evaluated.map(|e| (cmds, revision, e));
        }
    }

    /// The bodies the window's Cut leaves a closed cavity in, as the last finished check found them:
    /// they stay while the Cut of newer inputs is worked out, so a value typed digit by digit or
    /// dragged doesn't take the window's warning away and bring it back.
    pub(crate) fn sealed(&self) -> &[String] {
        &self.sealed
    }

    /// A check of exactly `cmds` at `revision` is running.
    fn running_for(&self, cmds: &[(String, Value)], revision: u64) -> bool {
        self.running.as_ref().is_some_and(|(_, c, r, _)| c == cmds && *r == revision)
    }

    /// The Join a check evaluated for exactly `cmds` at `revision`, for OK.
    pub(crate) fn joined_for(&self, cmds: &[(String, Value)], revision: u64) -> Option<solidcraft_engine::Evaluated> {
        self.joined.as_ref().filter(|(c, r, _)| c == cmds && *r == revision).map(|(_, _, e)| e.clone())
    }

    /// The finished check of `cmds` (`key`), or None while it runs or waits; one is started when
    /// none runs. A check for older inputs is asked to stop and left behind, and the latest
    /// inputs then wait to stand still for [`QUIET_MS`] (T-4536); with [`DETACHED`] of them
    /// still running, the running one goes to its end first, and the latest inputs go next.
    fn result(
        &mut self,
        key: u64,
        ahead: impl FnOnce() -> solidcraft_engine::Ahead,
        cmds: Vec<(String, Value)>,
        revision: u64,
        check: Check,
    ) -> Option<Option<Addition>> {
        let now = crate::now_ms();
        self.waiting = false;
        if let Some((k, result)) = self.done
            && k == key
        {
            return Some(result);
        }
        // Inputs that changed while their check still ran (a value being typed): that check is
        // left behind, and the new inputs wait to stand still. Inputs that changed again while
        // waiting wait again. Otherwise they start at once.
        if self.running.as_ref().is_some_and(|(k, ..)| *k != key) {
            self.detach();
            if self.inputs.is_none_or(|(k, _)| k != key) {
                self.inputs = Some((key, now));
            }
        }
        let quiet = match self.inputs {
            Some((k, since)) if k == key => now - since >= QUIET_MS,
            Some((_, since)) if now - since < QUIET_MS => {
                self.inputs = Some((key, now));
                false
            }
            _ => true,
        };
        if self.running.is_none() {
            if quiet {
                self.start(key, ahead(), cmds, revision, check);
            } else {
                self.waiting = true;
            }
        }
        self.done.filter(|(k, _)| *k == key).map(|(_, r)| r)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start(&mut self, key: u64, ahead: solidcraft_engine::Ahead, cmds: Vec<(String, Value)>, revision: u64, check: Check) {
        let (tx, rx) = std::sync::mpsc::channel();
        let job = cmds.clone();
        let progress = std::sync::Arc::new(solidcraft_engine::doc::progress::Progress::default());
        let watching = progress.clone();
        #[cfg(test)]
        let held = self.held.take();
        let spawned = solidcraft_engine::kernel::kernel_thread("operation check").spawn(move || {
            #[cfg(test)]
            if let Some(latch) = &held {
                latch.wait();
            }
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                solidcraft_engine::doc::progress::watch(watching, || run(ahead, &job, check))
            }))
            .unwrap_or_default();
            let _ = tx.send(found);
        });
        match spawned {
            Ok(_) => {
                self.running = Some((key, cmds, revision, rx));
                self.progress = Some(progress);
            }
            Err(_) => {
                self.done = Some((key, None));
                self.sealed.clear();
            }
        }
    }

    /// No threads on the web: check right away.
    #[cfg(target_arch = "wasm32")]
    fn start(&mut self, key: u64, ahead: solidcraft_engine::Ahead, cmds: Vec<(String, Value)>, revision: u64, check: Check) {
        let found = run(ahead, &cmds, check);
        self.done = Some((key, found.addition));
        self.sealed = found.sealed;
        self.joined = found.evaluated.map(|e| (cmds, revision, e));
    }
}

/// What `check` finds of `cmds`.
fn run(ahead: solidcraft_engine::Ahead, cmds: &[(String, Value)], check: Check) -> Found {
    match check {
        Check::Choose { inside } => {
            let (addition, evaluated) = ahead.addition(cmds, inside);
            Found { addition, evaluated, ..Found::default() }
        }
        Check::Join => Found { evaluated: ahead.evaluate(cmds).ok(), ..Found::default() },
        Check::Cut => {
            ahead.evaluate_cut(cmds).map_or_else(|_| Found::default(), |(e, sealed)| Found { evaluated: Some(e), sealed, ..Found::default() })
        }
    }
}

/// The window's commands as the check runs them (New Body, Join or a Cut this window chose all
/// run as the same Join), with what tells them from other inputs.
fn check_commands(cmds: &[(String, Value)], revision: u64, shown: Option<Vec<String>>, join_targets: &[String]) -> (Vec<(String, Value)>, u64) {
    let mut out = cmds.to_vec();
    for (command, p) in &mut out {
        let Some(map) = p.as_object_mut() else { continue };
        let has_auto_op = map.get_mut("operation").is_some_and(|op| {
            let matches = op.as_str().is_some_and(|o| matches!(o, "new" | "join" | "cut"));
            if matches {
                *op = Value::from("join");
            }
            matches
        });
        if !has_auto_op {
            continue;
        }
        // Only a cut keeps the material it removes (#29393): the Join the check runs keeps none,
        // and is refused with it. Body Name is only sent for New Body (or a cut keeping removed
        // material), so drop it here so every operation shares one check key.
        map.remove("keep_removed");
        map.remove("body_name");
        // Every window that chooses its operation sends Target Bodies on Join/Cut and omits them
        // on New Body, and a Join from a profile on a body's face defaults to that body (including
        // a moved subcomponent's body, #32041) while Cut defaults to All. Normalize every
        // operation to the same Join target scope so New Body, Join and Cut share one check key
        // (and the Join OK takes) instead of oscillating (#35310). The choice still goes by shown
        // bodies when some are hidden, though Target Bodies' All takes hidden bodies once made.
        map.remove("targets");
        map.remove("target_features");
        map.remove("all_bodies_touched");
        map.insert("participants".into(), Value::Array(Vec::new()));
        if !join_targets.is_empty() {
            map.insert("targets".into(), Value::from(join_targets.to_vec()));
        } else if let Some(shown) = &shown {
            map.insert("targets".into(), Value::from(shown.clone()));
        } else {
            map.insert("all_bodies_touched".into(), Value::Bool(true));
        }
        if command == "solid.extrude" && (map.contains_key("to") || map.contains_key("to2")) {
            map.insert("to_body_apart".into(), Value::Bool(true));
        }
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(&out).unwrap_or_default().hash(&mut h);
    revision.hash(&mut h);
    (out, h.finish())
}

/// Bring the window's operation in step with its material (once per frame, after Extrude's own
/// choice and before the window is drawn), then work out its Cut beside it.
pub fn update(app: &mut SolveApp, d: &mut Dialog) {
    choose(app, d);
    cut_ahead(app, d);
}

/// The window's own choice of operation, and the Join it is evaluated by.
fn choose(app: &mut SolveApp, d: &mut Dialog) {
    d.op_auto.pending = false;
    // A check still running is taken in whatever the window does now, so it never looks busy.
    app.op_check.poll();
    // Inputs wait to stand still only while the window still asks for their check.
    app.op_check.waiting = false;
    let picked = std::mem::take(&mut d.op_auto.picked);
    // A window that doesn't choose (or no longer does) has no check running for it.
    let Some(rule) = rule(&d.kind) else {
        app.op_check.abandon();
        return;
    };
    if d.editing.is_some() {
        app.op_check.abandon();
        return;
    }
    let Some(op) = operation(&mut d.kind).map(|op| *op) else { return };
    // Turned off in Preferences › Design: the window keeps its operation, as before.
    if !app.preferences.auto_operation {
        join_ahead(app, d, op);
        return;
    }
    let changed = if rule.extrude { !matches!(d.kind, Kind::Extrude { auto_op: true, .. }) } else { d.op_auto.set.is_some_and(|set| set != op) };
    if picked || changed || crate::dialogs::targets::picked_by_hand(&d.inputs, &d.auto_targets) {
        d.op_auto.manual = true;
        // Extrude's own choice stops too.
        if let Kind::Extrude { auto_op, .. } = &mut d.kind {
            *auto_op = false;
        }
    }
    if d.op_auto.manual {
        join_ahead(app, d, op);
        return;
    }
    // Extrude cuts into a body by its own rule; this one doesn't undo that.
    if rule.extrude && op == CUT {
        d.op_auto.set = Some(op);
        return;
    }
    // No shown body to join: nothing to check. Nor with no body at all, as after an Undo that took
    // the last one while the window is open: the Cut chosen for it would refuse OK (#34244).
    // Pinned by `an_undo_of_the_last_body_sets_the_window_back_to_new_body`.
    if app.session.model.state().bodies.is_empty() || solidcraft_engine::shown_scope(&app.session).is_some_and(|shown| shown.is_empty()) {
        if let Some(slot) = operation(&mut d.kind) {
            *slot = NEW;
        }
        d.op_auto.set = Some(NEW);
        d.op_auto.held = Some(NEW);
        return;
    }
    let Ok(cmds) = crate::dialogs::apply_commands(app, d) else {
        d.op_auto.set = Some(op);
        return;
    };
    let join_targets = crate::dialogs::targets::join_default_targets(&app.session, d);
    let (cmds, key) = check_commands(&cmds, app.session.revision, solidcraft_engine::shown_scope(&app.session), &join_targets);
    let session = &app.session;
    let found = app.op_check.result(key, || session.ahead(), cmds, session.revision, Check::Choose { inside: rule.cut });
    let chosen = match found {
        Some(Some(Addition::Apart)) => Some(NEW),
        Some(Some(Addition::Joins)) => Some(JOIN),
        Some(Some(Addition::Inside)) if rule.cut => Some(CUT),
        // Extrude goes into material only by its own rule.
        Some(Some(Addition::Inside)) => Some(JOIN),
        // No check to go by (no body, a Join that fails): the operation stays.
        Some(None) => None,
        None => {
            d.op_auto.pending = true;
            // Extrude's own choice comes back every frame: hold the last finished one.
            if rule.extrude { d.op_auto.held } else { None }
        }
    };
    let now = chosen.unwrap_or(op);
    if rule.extrude && found.is_some() {
        d.op_auto.held = chosen;
    }
    if let Some(slot) = operation(&mut d.kind) {
        *slot = now;
    }
    d.op_auto.set = Some(now);
}

/// A Join the window keeps (picked by hand, or the window doesn't choose): evaluated ahead on a
/// copy of the design, off the window thread, so OK takes it rather than running the boolean
/// then (T-4536); OK waits for it as for a check. Another operation runs nothing ahead. Not on
/// the web, where it would hold the window at every change of the inputs instead of once.
fn join_ahead(app: &mut SolveApp, d: &mut Dialog, op: usize) {
    if op != JOIN || cfg!(target_arch = "wasm32") {
        app.op_check.abandon();
        return;
    }
    let Ok(cmds) = crate::dialogs::apply_commands(app, d) else {
        app.op_check.abandon();
        return;
    };
    // The window's own check already evaluated this Join, or is evaluating it (a Join it chose
    // and that was then picked by hand).
    let revision = app.session.revision;
    if app.op_check.joined_for(&cmds, revision).is_some() {
        return;
    }
    if app.op_check.running_for(&cmds, revision) {
        d.op_auto.pending = true;
        return;
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("join ahead", serde_json::to_string(&cmds).unwrap_or_default(), app.session.revision).hash(&mut h);
    let session = &app.session;
    let found = app.op_check.result(h.finish(), || session.ahead(), cmds, session.revision, Check::Join);
    d.op_auto.pending = found.is_none();
}

impl SolveApp {
    /// What was evaluated beside the window `d` for exactly `cmds`, for its OK to take: its Join, or
    /// a new feature's Cut. An edit runs on the design as it was before the window opened, so it
    /// computes its own.
    pub(crate) fn evaluated_beside(&self, d: &Dialog, cmds: &[(String, Value)]) -> Option<solidcraft_engine::Evaluated> {
        let revision = self.session.revision;
        let cut = || if d.editing.is_none() { self.cut_check.joined_for(cmds, revision) } else { None };
        self.op_check.joined_for(cmds, revision).or_else(cut)
    }
}

/// Whether the window is set to Cut: the commands of any other are not worked out for its cut,
/// which [`cut_ahead`] would do on every frame.
fn set_to_cut(kind: &Kind) -> bool {
    match kind {
        // The one window with an Operation and no Target Bodies.
        Kind::BoundaryFill { operation, .. } => *operation == CUT,
        kind => crate::dialogs::targets::operation(kind) == Some(CUT),
    }
}

/// Whether what the window makes can cut: a window with an Operation when that is Cut, and one
/// without (a Pattern, a Mirror) always, as the features it copies may.
pub(crate) fn may_cut(kind: &Kind) -> bool {
    let operation = match kind {
        Kind::BoundaryFill { operation, .. } | Kind::Combine { operation, .. } => Some(*operation),
        kind => crate::dialogs::targets::operation(kind),
    };
    operation.is_none_or(|operation| operation == CUT)
}

/// Forgets what was found about a cut in another window than the one `opened`, or in the design as
/// it was before. Asked by [`cut_ahead`], and by a preview before it runs: on the web a preview is
/// worked out at once, so asked only afterwards, the names it had just found went with the old ones.
pub(crate) fn forget_sealed_of_others(app: &mut SolveApp, opened: u64) {
    let of = Some((opened, app.session.revision));
    if app.cut_check.cut_of != of {
        app.cut_check.abandon();
        app.cut_check.cut_of = of;
        // (what a preview that runs its cut found goes the same way)
        app.preview.sealed.clear();
    }
}

/// The Cut an open window makes or edits, evaluated on a copy of the design off the window thread:
/// its preview draws the tool alone, so only this tells the window that the cut leaves a closed
/// cavity (#35111). A new cut's OK takes it when it is done (`Dialog::editing` runs its own), and
/// doesn't wait for it. What it finds goes with its window, and with the design it was found in
/// (an Apply changes that): the note of one cut never stands in the window of another. Nothing
/// runs for a window whose preview is off, nor on the web, where it would hold the window at every
/// change of the inputs.
fn cut_ahead(app: &mut SolveApp, d: &Dialog) {
    app.cut_check.poll();
    app.cut_check.waiting = false;
    forget_sealed_of_others(app, d.opened);
    let shows = !cfg!(target_arch = "wasm32") && set_to_cut(&d.kind) && d.previews() && d.preview_enabled;
    let cut = shows.then(|| crate::dialogs::apply_commands(app, d).ok()).flatten().filter(|cmds| crate::preview::cuts_with_a_tool(cmds));
    let Some(cmds) = cut else {
        app.cut_check.abandon();
        return;
    };
    use std::hash::{Hash, Hasher};
    let session = &app.session;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("cut", serde_json::to_string(&cmds).unwrap_or_default(), session.revision).hash(&mut h);
    app.cut_check.result(h.finish(), || session.ahead(), cmds, session.revision, Check::Cut);
}

/// Where a pick in an Operation row is noted for the next [`update`]. A Join, Cut or Intersect
/// shows Target Bodies right under the row.
pub fn op_row(host: &mut impl crate::dialogs::tool_body::ToolBody, id: &str, operation: &mut usize, auto: &mut OpAuto) -> bool {
    labelled_row(host, id, &crate::dialogs::OP_LABELS, operation, auto)
}

/// The Operation row of Extrude and Revolve, which also offers New Component. The window never chooses that one
/// by itself.
pub fn component_op_row(host: &mut impl crate::dialogs::tool_body::ToolBody, id: &str, operation: &mut usize, auto: &mut OpAuto) -> bool {
    labelled_row(host, id, &crate::dialogs_new_component::LABELS, operation, auto)
}

fn labelled_row(host: &mut impl crate::dialogs::tool_body::ToolBody, id: &str, labels: &[&str], operation: &mut usize, auto: &mut OpAuto) -> bool {
    let mut picked = false;
    let reveals = [crate::dialogs::targets::TARGETS];
    host.show([crate::tool_form::Field::pick_choice(id, "Operation", operation, labels, &mut picked).reveals(&reveals)]);
    auto.picked |= picked;
    picked
}

/// OK in a window still waiting for its check: it applies once the check is in. Returns whether
/// OK applies now (`again`: Apply, which keeps the window open). `held`: it waits for something else too.
pub fn hold_ok(d: &mut Dialog, ok: bool, again: &mut bool, cancel: bool, held: bool) -> bool {
    let pending = d.op_auto.pending || held;
    if cancel {
        d.op_auto.ok_waiting = None;
        return false;
    }
    if ok && pending {
        d.op_auto.ok_waiting = Some(*again);
        return false;
    }
    if let Some(waiting) = d.op_auto.ok_waiting
        && !pending
    {
        d.op_auto.ok_waiting = None;
        *again = waiting;
        return true;
    }
    ok
}

/// The message of [`scope_targets`]'s refusal.
const NO_SHOWN_BODY: &str = "dialog.no_shown_body_show_one";

/// Whether `error` is [`scope_targets`]'s refusal: every body is hidden, so there is nothing to
/// change.
pub fn no_shown_body(error: &str) -> bool {
    error == solidcraft_ui_text::tr_by_id(NO_SHOWN_BODY)
}

/// The shown bodies as the `targets` of a new Emboss or Deboss that names none, when some bodies
/// are hidden: a hidden body is left alone. With none shown, it has nothing to change. An edit
/// keeps what it was saved with. Every other window with an operation names its bodies in
/// Target Bodies ([`crate::dialogs::targets`]).
pub fn scope_targets(app: &SolveApp, d: &Dialog, cmds: &mut [(String, Value)]) -> Result<(), String> {
    if !matches!(d.kind, Kind::Emboss { .. }) || d.editing.is_some() {
        return Ok(());
    }
    // A Deboss is a cut: a shown mesh body beside a solid is not one of its targets (#33717).
    let deboss = matches!(d.kind, Kind::Emboss { deboss: true, .. });
    let operation = if deboss { solidcraft_engine::doc::Operation::Cut } else { solidcraft_engine::doc::Operation::Join };
    let Some(shown) = solidcraft_engine::shown_scope_for(&app.session, operation) else { return Ok(()) };
    for (_, p) in cmds {
        // With a Target Face an Emboss names that face's body as its target, so it is left as it is.
        let named = ["targets", "participants"].iter().any(|k| p.get(*k).and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
        if named {
            continue;
        }
        if shown.is_empty() {
            return Err(solidcraft_ui_text::tr_by_id(NO_SHOWN_BODY).to_string());
        }
        if let Some(map) = p.as_object_mut() {
            map.insert("targets".into(), Value::from(shown.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "op_auto_tests.rs"]
mod tests;
