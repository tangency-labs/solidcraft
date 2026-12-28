//! Synchronous Move/Copy capture. The dialog remains the only live draft.
//! The edit session owns its rollback snapshot until release or capture loss.
pub mod exact_pair;
mod fields;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_move;
use crate::gizmo::{self, Drag, Handle, Triad};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_ui_intent::manipulation::{Candidate, Capture, Edit, EditSession};
use solidcraft_ui_intent::{HostInstance, InstanceEpoch, NodeId, ValueData};

#[derive(Default)]
pub(crate) struct State {
    serial: u64,
    active: Option<Box<Transaction>>,
    pair: Option<Box<exact_pair::Session>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Triad(Handle),
    Dial,
}

struct Transaction {
    instance: InstanceEpoch,
    document: (u64, u64),
    last: Writes,
    mode: Option<usize>,
    copying: bool,
    picks: Vec<Vec<Sel>>,
    design: u64,
    source: Source,
    basis: [Vec3; 2],
    initial: Candidate,
    node: NodeId,
    capture: Capture,
    samples: u64,
    sequence: u64,
    edit: EditSession<Option<Dialog>>,
}

// Keep the existing automation handles stable across presentation changes.
const MOVE_DIAL: &str = "move_rotate";
const MEMBER_DIAL: &str = "rotate_member";
pub(crate) const DIAL_NAMES: [&str; 2] = [MOVE_DIAL, MEMBER_DIAL];

pub(crate) struct Presentation {
    pub value_box: bool,
    pub dial: Option<Dial>,
}

pub(crate) struct Dial {
    pub name: &'static str,
    pub centre: Vec3,
    pub axis: Vec3,
    pub angle: f64,
}

/// Both dialogs own their canvas even before a usable axis is picked.
/// The renderer only needs the optional dial and whether to show the box.
pub(crate) fn presentation(app: &SolveApp, d: &Dialog) -> Option<Presentation> {
    let (value_box, name, text, axis) = match &d.kind {
        Kind::Move { angle, .. } => (true, MOVE_DIAL, angle, dialogs_move::rotation_axis(app, d)),
        Kind::RotateMember(c) => (false, MEMBER_DIAL, &c.angle, crate::dialogs_rotate_member::dial(app, &d.inputs)),
        _ => return None,
    };
    let dial = axis.and_then(|(centre, axis)| {
        let angle = crate::length_input::eval_or_zero(&app.session.doc, text, solidcraft_engine::doc::expr::Kind::Angle).unwrap_or(0.);
        angle.is_finite().then_some(Dial { name, centre, axis, angle })
    });
    Some(Presentation { value_box, dial })
}

fn mode(d: &Dialog) -> Option<usize> {
    match &d.kind {
        Kind::Move { mode, .. } => Some(*mode),
        _ => None,
    }
}

fn copying(d: &Dialog) -> bool {
    d.extra.get("copy").and_then(serde_json::Value::as_bool).unwrap_or(false)
}

fn design(app: &SolveApp) -> u64 {
    app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id)
}

// A ring can bake an earlier rotation and recenter the pivot as well as
// changing its angle. Track just the fields the reducer can write.
const SUPPORT: [&str; 8] = ["pivot", "origin", "order", "chain", "drag0", "drag0_fields", "ring_set", "value_field"];

struct Writes {
    fields: Vec<String>,
    support: [Option<serde_json::Value>; SUPPORT.len()],
}

impl Writes {
    fn read(d: &Dialog) -> Self {
        let fields = match &d.kind {
            Kind::Move { x, y, z, rx, ry, rz, angle, .. } => [x, y, z, rx, ry, rz, angle].into_iter().cloned().collect(),
            Kind::RotateMember(c) => vec![c.angle.clone()],
            _ => Vec::new(),
        };
        Self { fields, support: SUPPORT.map(|key| d.extra.get(key).cloned()) }
    }

    fn current(&self, d: &Dialog) -> bool {
        let same = match &d.kind {
            Kind::Move { x, y, z, rx, ry, rz, angle, .. } => [x, y, z, rx, ry, rz, angle].into_iter().eq(&self.fields),
            Kind::RotateMember(c) => self.fields.first() == Some(&c.angle),
            _ => false,
        };
        // Changing which value box has focus does not change the move.
        same && SUPPORT.iter().zip(&self.support).all(|(&key, old)| key == "value_field" || d.extra.get(key) == old.as_ref())
    }

    fn restore(&self, d: &mut Dialog, before: &Dialog) {
        let original = Self::read(before);
        let fields = match &mut d.kind {
            Kind::Move { x, y, z, rx, ry, rz, angle, .. } => vec![x, y, z, rx, ry, rz, angle],
            Kind::RotateMember(c) => vec![&mut c.angle],
            _ => return,
        };
        for ((target, last), old) in fields.into_iter().zip(&self.fields).zip(original.fields) {
            if target == last {
                *target = old;
            }
        }
        for ((key, last), old) in SUPPORT.into_iter().zip(&self.support).zip(original.support) {
            if d.extra.get(key) == last.as_ref() {
                if let Some(value) = old {
                    d.extra.insert(key.into(), value);
                } else {
                    d.extra.remove(key);
                }
            }
        }
    }
}

impl Transaction {
    fn matches(&self, app: &SolveApp, d: &Dialog) -> bool {
        self.instance.instance == d.opened
            && self.document == (app.session.uid, app.session.revision)
            && self.last.current(d)
            && self.mode == mode(d)
            && self.copying == copying(d)
            && d.inputs.iter().map(|i| &i.items).eq(self.picks.iter())
    }
}

pub(crate) fn controls(app: &SolveApp, d: &Dialog, t: &Triad, handle: Handle, basis: [Vec3; 2]) -> Option<fields::Control> {
    Some(fields::triad(app, d, t, handle, basis)?.control())
}

pub(crate) fn dial_controls(app: &SolveApp, d: &Dialog, centre: Vec3, axis: Vec3) -> Option<fields::Control> {
    Some(fields::dial(app, d, centre, axis)?.control())
}

pub(crate) fn can_apply(app: &SolveApp, d: &Dialog) -> bool {
    app.move_session.active.as_ref().is_none_or(|t| t.document.0 != app.session.uid || t.instance.instance != d.opened)
        && !exact_pair::editing(app, d)
}

/// Forget captures whose document or selected support has been replaced.
/// Never copy the previous dialog's draft over a new target.
pub(crate) fn prepare(app: &mut SolveApp) -> bool {
    exact_pair::prepare(app);
    let Some(t) = app.move_session.active.as_ref() else { return true };
    if app.dialog.as_ref().is_none_or(|d| !t.matches(app, d)) {
        cancel(app);
        return false;
    }
    true
}

pub(crate) fn owns_view(app: &SolveApp) -> bool {
    app.move_session.active.as_ref().is_none_or(|t| t.design == design(app))
}

/// The canvas checks that a visible control still supplies samples. A
/// snapped turn can stay at the grab for several frames before its first edit.
pub(crate) fn progress(app: &SolveApp) -> Option<(u64, u64)> {
    app.move_session.active.as_ref().map(|t| (t.capture.id, t.samples))
}

pub(crate) fn cancel(app: &mut SolveApp) {
    let Some(mut t) = app.move_session.active.take() else { return };
    let mut before = None;
    if t.document.0 == app.session.uid
        && let Some(d) = app.dialog.as_mut()
        && d.opened == t.instance.instance
        && matches!(d.kind, Kind::Move { .. } | Kind::RotateMember(_))
        && t.mode == mode(d)
        && t.edit.with_draft(&mut before, |edit| edit.disconnect(HostInstance::default()))
        && let Some(original) = before
    {
        t.last.restore(d, &original);
        d.drag_undo.cancel_handle();
    }
}

fn begin(app: &mut SolveApp, source: Source, basis: [Vec3; 2], triad: Option<&Triad>, centre: Vec3) -> Result<(), String> {
    let d = app.dialog.as_ref().ok_or("missing Move dialog")?;
    if exact_pair::editing(app, d) {
        return Err("Move is already being edited".into());
    }
    app.move_session.pair = None;
    let serial = app.move_session.serial.checked_add(1).ok_or("Move capture exhausted")?;
    let declaration = match source {
        Source::Triad(h) => fields::triad(app, d, triad.ok_or("missing triad")?, h, basis),
        Source::Dial => fields::dial(app, d, centre, basis[0]),
    }
    .ok_or("unavailable Move field")?;
    let canvas = declaration.canvas(serial)?;
    let (_, operation, initial) = declaration.control();
    let instance = InstanceEpoch { module: "tool".into(), instance: d.opened };
    let mut edit = EditSession::new(instance.clone(), &canvas, None)?;
    let capture = Capture { id: serial, revision: edit.revision() };
    let intent = Edit::Begin { operation, capture }.intent(instance.clone(), canvas.id.clone())?;
    let picks = d.inputs.iter().map(|i| i.items.clone()).collect();
    let mode = mode(d);
    let copying = copying(d);
    let last = Writes::read(d);
    edit.with_draft(&mut app.dialog, |edit| edit.handle(HostInstance::default(), intent, |_, _| Ok(()))).map_err(|_| "stale Move capture")?;
    app.move_session.serial = serial;
    app.move_session.active = Some(Box::new(Transaction {
        instance,
        document: (app.session.uid, app.session.revision),
        last,
        mode,
        copying,
        picks,
        design: design(app),
        source,
        basis,
        initial,
        node: canvas.id,
        capture,
        samples: 0,
        sequence: 0,
        edit,
    }));
    Ok(())
}

pub(crate) fn drag(app: &mut SolveApp, t: &Triad, g: Drag, candidate: Candidate, basis: [Vec3; 2]) -> Result<(), String> {
    let source = Source::Triad(g.handle);
    if g.started {
        if app.move_session.active.is_some() {
            return Err("Move is already being edited".into());
        }
        begin(app, source, basis, Some(t), t.center)?;
    }
    submit(app, source, candidate, g.done)
}

pub(crate) fn dial(app: &mut SolveApp, centre: Vec3, axis: Vec3, candidate: Candidate, started: bool, done: bool) -> Result<(), String> {
    if started {
        if app.move_session.active.is_some() {
            return Err("Move is already being edited".into());
        }
        begin(app, Source::Dial, [axis, Vec3::ZERO], None, centre)?;
    }
    submit(app, Source::Dial, candidate, done)
}

fn submit(app: &mut SolveApp, source: Source, candidate: Candidate, done: bool) -> Result<(), String> {
    if !prepare(app) || !owns_view(app) || app.applying.is_some() {
        return Err("Move target changed".into());
    }
    let t = app.move_session.active.as_mut().filter(|t| t.source == source).ok_or("stale Move grip")?;
    t.samples = t.samples.checked_add(1).ok_or("Move sample count exhausted")?;
    // A press on an incomplete expression must not author its repair value.
    if !done && t.sequence == 0 && candidate == t.initial && matches!(candidate, Candidate::Turn(_)) {
        return Ok(());
    }
    if done && candidate == t.initial {
        // Returning to the press restores expressions, including a baked ring.
        cancel(app);
        // A click can arrive as a zero-distance drag. Restoring the draft
        // also restores the old box axis, but Up selects the clicked field.
        if let Source::Triad(handle) = source
            && let Some(d) = app.dialog.as_mut()
        {
            dialogs_move::show_handle_value(d, handle);
        }
        return Ok(());
    }
    t.sequence = t.sequence.checked_add(1).ok_or("Move sequence exhausted")?;
    let (capture, sequence, value) = (t.capture, t.sequence, candidate);
    let edit = if done { Edit::Commit { capture, sequence, value } } else { Edit::Update { capture, sequence, value } };
    let intent = match edit.intent(t.instance.clone(), t.node.clone()) {
        Ok(intent) => intent,
        Err(reason) => {
            cancel(app);
            return Err(reason);
        }
    };
    let mut t = app.move_session.active.take().ok_or("missing Move capture")?;
    let mut dialog = app.dialog.take();
    let (basis, initial) = (t.basis, t.initial.clone());
    let result = t.edit.with_draft(&mut dialog, |edit| {
        let outcome = edit.handle(HostInstance::default(), intent, |draft, writes| {
            let d = draft.as_mut().ok_or("missing Move draft")?;
            let next = match writes {
                [(_, ValueData::Length(n))] => Candidate::Span(*n),
                [(_, ValueData::Length(u)), (_, ValueData::Length(v))] => Candidate::Translate([*u, *v]),
                [(_, ValueData::Angle(a))] => Candidate::Turn(*a),
                _ => return Err("invalid Move values".into()),
            };
            match source {
                Source::Triad(handle) => {
                    let change = gizmo::change(handle, basis, initial, next).ok_or("invalid Move change")?;
                    dialogs_move::drag(app, d, Drag { handle, change, started: sequence == 1, done });
                }
                Source::Dial => {
                    let Candidate::Turn(a) = next else { return Err("expected angle".into()) };
                    let angle = match &mut d.kind {
                        Kind::Move { mode: dialogs_move::ROTATE, angle, .. } => angle,
                        Kind::RotateMember(c) => &mut c.angle,
                        _ => return Err("missing Move angle".into()),
                    };
                    *angle = dialogs_move::deg(a);
                }
            }
            Ok(())
        });
        if outcome.is_err() {
            edit.disconnect(HostInstance::default());
        }
        outcome
    });
    if result.is_err()
        && let Some(d) = dialog.as_mut()
    {
        d.drag_undo.cancel_handle();
    }
    app.dialog = dialog;
    if !done && result.is_ok() {
        if let Some(d) = app.dialog.as_ref() {
            t.last = Writes::read(d);
        }
        app.move_session.active = Some(t);
    }
    result.map(|_| ()).map_err(|_| "invalid Move input".into())
}
