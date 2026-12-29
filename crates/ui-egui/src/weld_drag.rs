//! Parts dragged while a weld's bead is still being built (W588c). The drag's command needs the bead
//! ([`crate::weld_wait`]), so its frames are not run on the design: they are only shown ([`DragPreview`]), as a joint
//! drag's are. Let go, the command waits in the queue like a typed one, and the part stays shown where it was dropped,
//! see-through, until the command is done, taken back or cancelled. The design, and the build of its beads, know nothing
//! of it.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use solidcraft_engine::doc::{Document, Mat, ModelState};
use solidcraft_engine::{DragPreview, Session};

use crate::SolveApp;
use crate::weld_wait;

/// How a drag goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Begin {
    /// As ever.
    Now,
    /// Its frames are shown and its command waits.
    Shown,
    /// Not yet: the status line says so.
    Refused,
}

/// The design the parts are shown ahead of, its world and the moves not captured then.
struct Base {
    design: Arc<Document>,
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
}

/// A drag let go, its command in the queue.
#[derive(Clone)]
pub(crate) struct Dropped {
    serial: u64,
    /// The placements it moved, and where to (in their parents).
    moves: BTreeMap<u64, Mat>,
    /// A joint drag's: the design with its joints as shown, where the next one goes on.
    pose: Option<Box<Document>>,
}

/// The parts of a design shown where a drag brought them.
#[derive(Default)]
pub(crate) struct Ahead {
    base: Option<Base>,
    dropped: Vec<Dropped>,
    /// A drag whose frames are shown is under way, and its last frame: its command's parameters and what it moves.
    dragging: bool,
    frame: Option<(Value, BTreeMap<u64, Mat>)>,
    /// The bodies dropped, sorted.
    marked: Vec<String>,
}

impl Ahead {
    /// Whether a drag whose command will wait is under way: the queue rests meanwhile, and a save waits for it.
    pub(crate) fn dragging(&self) -> bool {
        self.dragging
    }

    /// The own world of `session`, their design, while parts are, or may be, shown ahead of it.
    pub(crate) fn world(&self, session: &Session) -> Option<Arc<ModelState>> {
        let base = self.base.as_ref()?;
        (Arc::ptr_eq(&base.design, &session.doc) && base.pending == session.pending_moves).then(|| base.world.clone())
    }

    fn moves(&self) -> BTreeMap<u64, Mat> {
        self.dropped.iter().flat_map(|d| &d.moves).map(|(o, m)| (*o, *m)).collect()
    }
}

/// Begin a drag whose command is `id`. While beads are being built, or behind drags dropped already, its frames are
/// shown where `can_show`. Behind any other waiting command it is refused: the part is not shown where that puts it.
pub(crate) fn begin(app: &mut SolveApp, id: &str, can_show: bool) -> Begin {
    if !weld_wait::may_wait(app) {
        return Begin::Now;
    }
    if !weld_wait::waiting(app) && !weld_wait::needs_beads(app, id) {
        return Begin::Now;
    }
    let dropped = |serial: u64| app.weld_ahead.dropped.iter().any(|d| d.serial == serial);
    let only_dropped = app.deferred.is_none() && app.deferred_queue.iter().all(|(id, _, serial)| weld_wait::is_save(id) || dropped(*serial));
    if !can_show || !only_dropped || !stand(app) {
        weld_wait::refuse_drag(app);
        return Begin::Refused;
    }
    app.weld_ahead.dragging = true;
    Begin::Shown
}

/// Whether the parts can be shown ahead of the design as it is now: its world is kept for that.
fn stand(app: &mut SolveApp) -> bool {
    if world(app).is_some() {
        return true;
    }
    app.session.drag_preview = None;
    let Ok(world) = app.session.world_state() else { return false };
    app.weld_ahead.base = Some(Base { design: app.session.doc.clone(), world, pending: app.session.pending_moves.clone() });
    true
}

/// [`Ahead::world`] of the design shown.
pub(crate) fn world(app: &SolveApp) -> Option<Arc<ModelState>> {
    app.weld_ahead.world(&app.session)
}

/// Whether the view shows parts ahead of the design now.
pub(crate) fn shown(app: &SolveApp) -> bool {
    app.weld_ahead.base.is_some() && !app.session.drag_moves().is_empty()
}

/// What the view draws a drag under way from, by moving its bodies ([`crate::viewport::joint_motions`]).
pub(crate) fn began_on(app: &SolveApp) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    let base = app.weld_ahead.base.as_ref().filter(|_| app.weld_ahead.frame.is_some())?;
    Some((&base.design, &base.world, &base.pending))
}

/// The bodies shown where they were dropped, drawn see-through while their moves wait.
pub(crate) fn marked(app: &SolveApp) -> Option<&[String]> {
    Some(app.weld_ahead.marked.as_slice()).filter(|marked| !marked.is_empty())
}

/// Whether no drag waits.
pub(crate) fn none(app: &SolveApp) -> bool {
    app.weld_ahead.dropped.is_empty()
}

/// Whether every drag that waits moved parts along their joints: the next one can go on from them ([`pose`]).
pub(crate) fn joints_only(app: &SolveApp) -> bool {
    app.weld_ahead.dropped.iter().all(|d| d.pose.is_some())
}

/// The design with its joints as the last drag dropped shows them.
pub(crate) fn pose(app: &SolveApp) -> Option<Document> {
    app.weld_ahead.dropped.last()?.pose.as_deref().cloned()
}

/// Where the placement `path` is shown, a frame of the drag under way left out.
pub(crate) fn placement(app: &SolveApp, path: &[u64]) -> solidcraft_engine::Result<solidcraft_engine::occurrences::OccurrencePlacement> {
    let ahead = app.weld_ahead.moves();
    if ahead.is_empty() {
        return app.session.occurrence_placement(path);
    }
    let mut moves = app.session.pending_moves.clone();
    moves.extend(ahead);
    app.session.occurrence_placement_with(path, &moves)
}

/// Show a frame of a free part's drag: what `occurrence.drag` with `params` would do.
pub(crate) fn frame(app: &mut SolveApp, params: Value) {
    if let Ok(moves) = app.session.drag_frame(&params, &app.weld_ahead.moves()) {
        app.weld_ahead.frame = Some((params, moves));
        show(app);
    }
}

/// Show the parts where the drags dropped, and the frame of the one under way, have them.
fn show(app: &mut SolveApp) {
    let mut moves = app.weld_ahead.moves();
    moves.extend(app.weld_ahead.frame.iter().flat_map(|(_, moves)| moves).map(|(o, m)| (*o, *m)));
    app.session.drag_preview = (!moves.is_empty()).then(|| DragPreview { design: app.session.doc.clone(), moves });
}

/// A free part's drag is let go: its last frame's command waits, or runs where the beads are ready now.
pub(crate) fn let_go(app: &mut SolveApp, id: &str) {
    app.weld_ahead.dragging = false;
    let Some((params, moves)) = app.weld_ahead.frame.take() else { return };
    // (dropped where it was taken: no move)
    let from = app.weld_ahead.moves();
    let place = |o: &u64| from.get(o).copied().or_else(|| app.session.doc.occurrences.iter().find(|x| x.id == *o).map(|x| x.transform));
    if moves.iter().all(|(o, m)| place(o) == Some(*m)) {
        show(app);
        return;
    }
    let result = app.run(id, params);
    keep(app, &result, moves, None);
}

/// The drag's command answered `result`: where it waits its `moves` stay shown, with a joint drag's `pose`.
pub(crate) fn keep(app: &mut SolveApp, result: &Result<Value, String>, moves: BTreeMap<u64, Mat>, pose: Option<Document>) {
    app.weld_ahead.dragging = false;
    let queued = app.deferred_queue.iter().rev().find(|(id, ..)| !weld_wait::is_save(id)).map(|(.., serial)| *serial);
    if let (Ok(Value::Null), Some(serial)) = (result, queued)
        && weld_wait::waiting(app)
        && stand(app)
    {
        app.weld_ahead.dropped.push(Dropped { serial, moves, pose: pose.map(Box::new) });
        mark(app);
        show(app);
    }
}

/// The drag dropped whose command is `serial`, for [`show_again`] once Undo took that out of the queue.
pub(crate) fn dropped(app: &SolveApp, serial: u64) -> Option<Dropped> {
    app.weld_ahead.dropped.iter().find(|d| d.serial == serial).cloned()
}

/// Redo asked for the command of `dropped` again, which answered `result`: where it waits, the parts are shown where they
/// were dropped at once.
pub(crate) fn show_again(app: &mut SolveApp, result: &Result<Value, String>, dropped: Dropped) {
    if !app.weld_ahead.dragging {
        keep(app, result, dropped.moves, dropped.pose.map(|pose| *pose));
    }
}

/// Take the drags dropped out of the queue, for one that holds them all.
pub(crate) fn take_back_all(app: &mut SolveApp) {
    let dropped = std::mem::take(&mut app.weld_ahead.dropped);
    app.deferred_queue.retain(|(_, _, serial)| !dropped.iter().any(|d| d.serial == *serial));
    weld_wait::settle(app);
}

/// Give up the drag under way whose frames are only shown, as Escape does: Undo takes it back before any drag dropped.
/// False where there is none.
pub(crate) fn give_up(app: &mut SolveApp) -> bool {
    if !app.weld_ahead.dragging {
        return false;
    }
    let _ = crate::occurrence_drag::cancel(app)
        || crate::occurrence_rotate::cancel(app)
        || crate::joint_drag::cancel(app)
        || crate::joint_handles::cancel(app);
    if app.weld_ahead.dragging {
        cancel(app);
    }
    true
}

/// `run` a program's requests on the design itself: what they read, measure, pick and export has the parts where the
/// design has them, as their commands do, not where a drag whose move waits shows them.
pub(crate) fn for_a_program(app: &mut SolveApp, run: impl FnOnce(&mut SolveApp)) {
    let aside = if shown(app) { app.session.drag_preview.take() } else { None };
    let design = app.session.uid;
    run(app);
    // (another tab shown since: [`settle`] shows it again there)
    if aside.is_some() && app.session.uid == design && app.session.drag_preview.is_none() {
        app.session.drag_preview = aside;
    }
}

/// Where each drag of a free part that waits will put it, from the design as it is now: its command moves the part on
/// from where the one before leaves it, and that one may be cancelled or refused. (A joint drag's command holds all those
/// before it.)
fn place_again(app: &mut SolveApp) {
    let mut dropped = std::mem::take(&mut app.weld_ahead.dropped);
    let mut moves = BTreeMap::new();
    for d in &mut dropped {
        if d.pose.is_none() {
            let queued = app.deferred_queue.iter().find(|(.., serial)| *serial == d.serial).map(|(_, params, _)| params);
            let params = queued.or_else(|| app.deferred.as_ref().filter(|job| job.serial == d.serial).map(|job| &job.command.1));
            d.moves = params.and_then(|params| app.session.drag_frame(params, &moves).ok()).unwrap_or_default();
        }
        moves.extend(d.moves.iter().map(|(o, m)| (*o, *m)));
    }
    app.weld_ahead.dropped = dropped;
}

/// Escape: the drag under way is given up, those dropped stay.
pub(crate) fn cancel(app: &mut SolveApp) {
    app.weld_ahead.dragging = false;
    app.weld_ahead.frame = None;
    if app.weld_ahead.base.is_some() {
        show(app);
    }
}

/// Name the bodies the drags dropped moved.
fn mark(app: &mut SolveApp) {
    let moved = app.weld_ahead.moves();
    let mut names = Vec::new();
    if !moved.is_empty() {
        let frames = app.session.doc.body_frames(&app.session.model.state());
        names.extend(frames.into_iter().filter(|(_, _, path, _)| path.iter().any(|o| moved.contains_key(o))).map(|(name, ..)| name));
        names.sort();
    }
    app.weld_ahead.marked = names;
}

/// Each frame: a drag whose command is done, taken back or cancelled is shown no longer, the others over the design as
/// it is now.
pub(crate) fn settle(app: &mut SolveApp) {
    if app.weld_ahead.base.is_none() {
        return;
    }
    // (a drag that ended without a word, another tab shown meanwhile)
    let active = crate::occurrence_drag::active(app)
        || crate::occurrence_rotate::active(app)
        || crate::joint_drag::active(app)
        || crate::joint_handles::active(app);
    if app.weld_ahead.dragging && !active {
        cancel(app);
    }
    // (the queue rests during a drag: a drop gone meanwhile was cancelled, and this drag began where it had the part)
    if app.weld_ahead.dropped.iter().any(|d| !app.heavy_waiting(d.serial)) {
        give_up(app);
    }
    if app.weld_ahead.dragging {
        return;
    }
    let mut dropped = std::mem::take(&mut app.weld_ahead.dropped);
    let before = dropped.len();
    dropped.retain(|d| app.heavy_waiting(d.serial));
    let changed = dropped.len() != before;
    app.weld_ahead.dropped = dropped;
    if app.weld_ahead.dropped.is_empty() {
        // (a frame shown by a joint drag that did not wait is its own)
        if changed || (shown(app) && !active) {
            app.session.drag_preview = None;
        }
        app.weld_ahead.base = None;
        app.weld_ahead.marked.clear();
        return;
    }
    let moved_on = world(app).is_none();
    if moved_on && !stand(app) {
        return;
    }
    if changed || moved_on {
        place_again(app);
        mark(app);
    }
    if changed || moved_on || app.session.drag_preview.is_none() {
        show(app);
    }
}
