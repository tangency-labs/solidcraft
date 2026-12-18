//! Transaction adapter for the existing solid and surface Extrude dialogs.
//! The queue transports typed intents. The Dialog remains the authored draft.
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::extrude_fields::{MODULE, Slot};
use solidcraft_engine::Sel;
use solidcraft_ui_intent::manipulation::{EditSession, ManipulationSet, PreviewTag, Unit};
use solidcraft_ui_intent::{Act, HostInstance, InstanceEpoch, Intent, IntentQueue, IntentSink, Node, NodeId, NodeKind, Phase, Rejection, ValueData};

#[derive(Default)]
pub(crate) struct State {
    queue: IntentQueue,
    transaction: Option<Box<Transaction>>,
}

struct Transaction {
    session: u64,
    opened: u64,
    document: u64,
    mode: Mode,
    picks: Vec<(&'static str, Vec<Sel>)>,
    pending: Option<PreviewTag>,
    edit: EditSession<Option<Dialog>>,
}

#[derive(PartialEq)]
enum Mode {
    Solid { direction: usize, thin: bool, all: bool, all2: bool, offset: bool, symmetric: bool, linked: bool, next: bool },
    Surface { direction: usize, object: bool, next: bool },
}

fn mode(d: &Dialog) -> Option<Mode> {
    match &d.kind {
        Kind::Extrude { direction, thin, all, all2, offset_start, symmetric_offset, taper2, .. } => Some(Mode::Solid {
            direction: *direction,
            thin: *thin,
            all: *all,
            all2: *all2,
            offset: *offset_start,
            symmetric: *symmetric_offset,
            linked: taper2.trim().is_empty(),
            next: d.extra.get("to_next").and_then(serde_json::Value::as_bool).unwrap_or(false),
        }),
        Kind::Surface(Surf::Extrude { direction, to_object, to_next, .. }) => {
            Some(Mode::Surface { direction: *direction, object: *to_object, next: *to_next })
        }
        _ => None,
    }
}

/// Target Bodies populated by Smart Extrude are derived from the drag,
/// whereas the profile, extent references and explicit targets own it.
fn picks(d: &Dialog) -> impl Iterator<Item = (&'static str, &[Sel])> {
    let smart = matches!(d.kind, Kind::Extrude { auto_op: true, .. });
    d.inputs.iter().filter(move |i| !smart || !crate::dialogs::targets::follows_default(i, &d.auto_targets)).map(|i| (i.label, i.items.as_slice()))
}

impl Transaction {
    fn matches(&self, app: &SolveApp, d: &Dialog) -> bool {
        self.document == app.session.revision && self.same_target(app, d)
    }

    fn same_target(&self, app: &SolveApp, d: &Dialog) -> bool {
        self.session == app.session.uid
            && self.opened == d.opened
            && mode(d).as_ref() == Some(&self.mode)
            && picks(d).eq(self.picks.iter().map(|(label, items)| (*label, items.as_slice())))
    }
}

pub(crate) fn instance(app: &SolveApp) -> Option<InstanceEpoch> {
    let d = app.dialog.as_ref()?;
    mode(d)?;
    Some(InstanceEpoch { module: MODULE.into(), instance: d.opened })
}

pub(crate) fn revision(app: &SolveApp) -> u64 {
    app.extrude_session.transaction.as_ref().filter(|t| app.dialog.as_ref().is_some_and(|d| d.opened == t.opened)).map_or(0, |t| t.edit.revision())
}

/// Open with the validated canvas that was indexed. A direct pull may have
/// a zero start in its fallback without overwriting the initial expression.
pub(crate) fn open(app: &mut SolveApp, canvas: &Node) -> Result<InstanceEpoch, String> {
    let epoch = instance(app).ok_or("Extrude is not open")?;
    let d = app.dialog.as_ref().ok_or("missing dialog")?;
    if app.applying.is_some() || app.extrude_session.transaction.as_ref().is_some_and(|t| t.matches(app, d) && t.edit.is_editing()) {
        return Err("Extrude is already being edited".into());
    }
    let edit = EditSession::new(epoch.clone(), canvas, None)?;
    if edit.revision() != revision(app) {
        return Err("stale Extrude description".into());
    }
    let transaction = Transaction {
        session: app.session.uid,
        opened: d.opened,
        document: app.session.revision,
        mode: mode(d).ok_or("missing Extrude mode")?,
        picks: picks(d).map(|(label, items)| (label, items.to_vec())).collect(),
        pending: preview(app).cloned(),
        edit,
    };
    // A sink retained by a previous gesture cannot address the new queue.
    app.extrude_session = State { transaction: Some(Box::new(transaction)), queue: IntentQueue::new() };
    Ok(epoch)
}

pub(crate) fn sink(app: &SolveApp) -> IntentSink {
    app.extrude_session.queue.sink(HostInstance::default())
}

/// Called from the existing OK boundary while the dialog is temporarily out
/// of app.dialog. This adapter never executes a document command itself.
pub(crate) fn can_apply(app: &SolveApp, d: &Dialog) -> bool {
    // Revision or pick changes invalidate updates, but a live sample
    // still belongs to this opening until the rollback has finished.
    !crate::canvas::extrude::editing(app, d)
        && app.extrude_session.transaction.as_ref().is_none_or(|t| t.session != app.session.uid || t.opened != d.opened || t.edit.can_apply())
}

pub(crate) fn preview(app: &SolveApp) -> Option<&PreviewTag> {
    let transaction = app.extrude_session.transaction.as_ref()?;
    if !transaction.matches(app, app.dialog.as_ref()?) || transaction.edit.error().is_some() {
        return None;
    }
    transaction.edit.preview().or(transaction.pending.as_ref())
}

pub(crate) fn intermediate(app: &SolveApp, launched: &PreviewTag) -> bool {
    app.extrude_session
        .transaction
        .as_ref()
        .is_some_and(|t| app.dialog.as_ref().is_some_and(|d| t.matches(app, d)) && t.edit.accepts_intermediate(launched))
}

pub(crate) fn invalid(app: &SolveApp) -> bool {
    app.extrude_session.transaction.as_ref().is_some_and(|t| t.edit.error().is_some() && app.dialog.as_ref().is_some_and(|d| t.matches(app, d)))
}

/// Existing fields and command builders own mode-specific semantics. Do not
/// materialize the second taper while it still follows the first.
fn write(app: &SolveApp, d: &mut Dialog, field: &NodeId, value: &ValueData, step: Option<f64>, authored: Option<&str>) -> Result<(), String> {
    let slot = Slot::from_field(field).ok_or("unknown Extrude driver")?;
    if slot.field(matches!(d.kind, Kind::Surface(_)))? != *field {
        return Err("wrong Extrude field".into());
    }
    let text = match (slot, value) {
        (Slot::Taper | Slot::Taper2, ValueData::Angle(radians)) if radians.to_degrees().is_finite() => {
            // Rounding is for the overlay label. An inward limit can be
            // smaller than a tenth of a degree on a long, narrow extrusion.
            format!("{}°", radians.to_degrees())
        }
        (Slot::Taper | Slot::Taper2, _) => return Err("expected taper angle".into()),
        (_, ValueData::Length(mm)) => match step {
            Some(step) if step.is_finite() && step > 0.0 => {
                crate::canvas::format_len_drag(&app.session.doc, *mm, step, app.preferences.length_decimals)
            }
            Some(_) => return Err("invalid length step".into()),
            None => crate::canvas::format_len(&app.session.doc, *mm),
        },
        _ => return Err("expected length".into()),
    };
    let target = match (&mut d.kind, slot) {
        (Kind::Extrude { distance, .. } | Kind::Surface(Surf::Extrude { distance, .. }), Slot::Distance) => distance,
        (Kind::Extrude { distance2, .. }, Slot::Distance2) => distance2,
        (Kind::Extrude { to_offset, .. } | Kind::Surface(Surf::Extrude { to_offset, .. }), Slot::ToOffset) => to_offset,
        (Kind::Extrude { to_offset2, .. }, Slot::ToOffset2) => to_offset2,
        (Kind::Extrude { start, .. }, Slot::StartOffset) => start,
        (Kind::Extrude { taper, taper_present, .. } | Kind::Surface(Surf::Extrude { taper, taper_present, .. }), Slot::Taper) => {
            *taper_present = true;
            taper
        }
        (Kind::Extrude { taper2, .. }, Slot::Taper2) if !taper2.trim().is_empty() => taper2,
        _ => return Err("unavailable Extrude driver".into()),
    };
    *target = authored.map_or(text, str::to_owned);
    if !slot.value(d, app)?.is_finite() {
        return Err("non-finite Extrude value".into());
    }
    Ok(())
}

/// Drain in arrival order before preview or Apply. Each accepted update edits
/// the existing Dialog atomically. No command, undo or worker runs here.
pub(crate) fn flush(app: &mut SolveApp, step: Option<f64>) -> Result<(), String> {
    drain(app, step, None)
}

/// The compact editor uses the same typed reducer as a drag. Preserve
/// its authored formula in the same atomic update as the evaluated value.
pub(crate) fn commit_expression(app: &mut SolveApp, canvas: &Node, slot: Slot, text: &str) -> Result<(), String> {
    let d = app.dialog.as_ref().ok_or("missing Extrude dialog")?;
    let node = slot.field(matches!(d.kind, Kind::Surface(_)))?;
    if slot.source(d).is_none() {
        return Err("unavailable Extrude driver".into());
    }
    let inherit = slot == Slot::Taper2 && text.trim().is_empty();
    let number = if inherit { Slot::Taper.value(d, app)? } else { slot.evaluate(app, text)? };
    let (unit, value) = match slot {
        Slot::Taper | Slot::Taper2 => (Unit::Radians, ValueData::Angle(number)),
        _ => (Unit::Millimetres, ValueData::Length(number)),
    };
    // An invalid local expression must not open and disconnect an attempt:
    // that advances the revision and the next paint would drop the buffer.
    let NodeKind::Canvas { data, fallback, .. } = &canvas.kind else { return Err("missing Extrude canvas".into()) };
    let set = ManipulationSet::decode_canvas(&canvas.id, data, fallback)?;
    let driver = set.driver(&node, unit).ok_or("unavailable Extrude driver")?;
    if !driver.accepts(number) {
        if let (Unit::Radians, Some(lo), Some(hi)) = (unit, driver.min, driver.max) {
            return Err(tr!("ui.loft_angle_out_of_range", min = &lo.to_degrees().to_string(), max = &hi.to_degrees().to_string()));
        }
        return Err("unavailable or out-of-range Extrude value".into());
    }
    let instance = open(app, canvas)?;
    sink(app)
        .post(Intent { instance, node, act: Act::SetAt { revision: revision(app), value }, phase: Phase::Commit })
        .map_err(|_| "closed Extrude queue")?;
    let result = drain(app, None, Some(if inherit { "" } else { text }));
    if result.is_err() {
        cancel(app);
    } else if inherit
        && let Some(transaction) = &mut app.extrude_session.transaction
        && let Mode::Solid { linked, .. } = &mut transaction.mode
    {
        // This accepted edit itself changes the mode. Keep its preview
        // current until the next declaration links the second field.
        *linked = true;
    }
    result
}

fn drain(app: &mut SolveApp, step: Option<f64>, authored: Option<&str>) -> Result<(), String> {
    let mut transaction = app.extrude_session.transaction.take().ok_or("no Extrude transaction")?;
    if app.applying.is_some() || !app.dialog.as_ref().is_some_and(|d| transaction.matches(app, d)) {
        // A document edit can invalidate a release while its dialog
        // still displays the last live sample. Cancel against its owner.
        app.extrude_session.transaction = Some(transaction);
        cancel(app);
        return Err("Extrude target changed".into());
    }
    let mut dialog = app.dialog.take();
    let mut result = Ok(());
    let batch = app.extrude_session.queue.drain();
    transaction.edit.with_draft(&mut dialog, |edit| {
        for post in batch {
            let outcome = edit.handle(post.host, post.intent, |draft, writes| {
                let [(field, value)] = writes else { return Err("expected a single Extrude field".into()) };
                write(app, draft.as_mut().ok_or("missing Extrude dialog")?, field, value, step, authored)
            });
            if let Err(rejection) = outcome {
                result = Err(match rejection {
                    Rejection::Stale(_) => "stale Extrude edit".into(),
                    Rejection::Invalid | Rejection::Invalidated(_) => edit.error().unwrap_or("invalid Extrude edit").to_owned(),
                });
            }
        }
    });
    app.dialog = dialog;
    app.extrude_session.transaction = Some(transaction);
    result
}

/// Losing a pointer or cancelling entry restores the captured expressions.
/// Never put a detached dialog back into a new document, mode or target.
pub(crate) fn cancel(app: &mut SolveApp) {
    app.extrude_session.queue = IntentQueue::new();
    if let Some(mut transaction) = app.extrude_session.transaction.take()
        && app.dialog.as_ref().is_some_and(|d| transaction.same_target(app, d))
        && app.applying.is_none()
    {
        if transaction.edit.with_draft(&mut app.dialog, |edit| edit.disconnect(HostInstance::default()))
            && let Some(d) = app.dialog.as_mut()
        {
            d.drag_undo.cancel_handle();
        }
        if transaction.document == app.session.revision {
            app.extrude_session.transaction = Some(transaction);
        }
    }
}
