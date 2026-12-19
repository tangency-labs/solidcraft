//! Move's exact Translate route. The selected operation and basis are
//! module state, never taken from an incoming SetAt or Activate message.
use super::{copying, design, fields, mode};
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    dialogs_move,
    gizmo::{self, Drag, Handle, Triad},
};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_manipulation::coverage::ExactRoutes;
use solidcraft_ui_intent::manipulation::{Candidate, EditSession, Motion, PairEdit};
use solidcraft_ui_intent::{HostInstance, InstanceEpoch, Intent, Node, NodeId, NodeKind, Outcome, Rejection, ValueData};

/// Project the canvas for the negotiated version only after reporting
/// coverage. Retain the original for routing actions from older clients.
pub struct Description {
    pub instance: InstanceEpoch,
    pub canvas: Node,
    pub pair: PairEdit,
    pub attempt: u64,
}

impl Description {
    pub fn routes(&self) -> ExactRoutes<'_> {
        ExactRoutes { canvas: &self.canvas, set_at: true, pairs: std::slice::from_ref(&self.pair), attempt_revision: self.attempt }
    }
}

pub(super) struct Session {
    description: Description,
    edit: EditSession<[String; 3]>,
    handle: Handle,
    plane: Option<usize>,
    basis: [Vec3; 2],
    offsets: [NodeId; 2],
    original: [String; 3],
    document: (u64, u64),
    design: u64,
    mode: Option<usize>,
    copying: bool,
    picks: Vec<Vec<Sel>>,
    extra: [Option<serde_json::Value>; 3],
    angles: [String; 4],
}

fn support(d: &Dialog) -> [Option<serde_json::Value>; 3] {
    ["pivot", "chain", "order"].map(|key| d.extra.get(key).cloned())
}

fn lengths(d: &Dialog) -> Option<[String; 3]> {
    let Kind::Move { x, y, z, .. } = &d.kind else { return None };
    Some([x.clone(), y.clone(), z.clone()])
}

fn replace(d: &mut Dialog, values: &[String; 3]) {
    if let Kind::Move { x, y, z, .. } = &mut d.kind {
        for (field, value) in [x, y, z].into_iter().zip(values) {
            field.clone_from(value);
        }
    }
}

impl Session {
    fn matches(&self, app: &SolveApp, d: &Dialog) -> bool {
        let Kind::Move { x, y, z, rx, ry, rz, angle, .. } = &d.kind else { return false };
        self.description.instance.instance == d.opened
            && self.document == (app.session.uid, app.session.revision)
            && self.mode == mode(d)
            && self.copying == copying(d)
            && [x, y, z] == self.edit.draft().each_ref()
            && [rx, ry, rz, angle] == self.angles.each_ref()
            && support(d) == self.extra
            && d.inputs.iter().map(|i| &i.items).eq(self.picks.iter())
    }

    fn show_staged(&mut self) {
        let Some((_, values)) = self.edit.staged_pair() else { return };
        let NodeKind::Canvas { fallback, .. } = &mut self.description.canvas.kind else { return };
        let NodeKind::Group { children, .. } = &mut fallback.kind else { return };
        for node in children {
            if let Some(i) = self.offsets.iter().position(|id| *id == node.id)
                && let NodeKind::Value(field) = &mut node.kind
                && let Some(n) = values[i]
            {
                field.value = ValueData::Length(n);
            }
        }
    }
}

pub(super) fn editing(app: &SolveApp, d: &Dialog) -> bool {
    app.move_session.pair.as_ref().is_some_and(|s| s.edit.is_editing() && s.description.instance.instance == d.opened)
}

pub(super) fn prepare(app: &mut SolveApp) {
    let Some(s) = app.move_session.pair.as_ref() else { return };
    if s.design == design(app) && app.dialog.as_ref().is_some_and(|d| s.matches(app, d)) {
        return;
    }
    leave(app);
}

/// Drop the owner before parking a dialog or replacing its view.
pub(crate) fn leave(app: &mut SolveApp) {
    let Some(s) = app.move_session.pair.take() else { return };
    // Changed picks or a document revision retire the attempt but leave
    // its live values in the same form. Restore only coordinates still
    // owned by that attempt, keeping newer panel text and picks.
    if s.edit.is_editing()
        && s.document.0 == app.session.uid
        && let Some(d) = app.dialog.as_mut()
        && d.opened == s.description.instance.instance
        && mode(d) == s.mode
        && let Kind::Move { x, y, z, .. } = &mut d.kind
    {
        for ((target, last), original) in [x, y, z].into_iter().zip(s.edit.draft()).zip(&s.original) {
            if target == last {
                target.clone_from(original)
            }
        }
    }
}

/// Select one legal pair. Only a three-axis Ball uses the supplied view
/// basis. Planes and planar joints always use the tool's own axes.
pub fn describe(app: &mut SolveApp, handle: Handle, view_basis: Option<[Vec3; 2]>) -> Result<&Description, String> {
    prepare(app);
    if app.applying.is_some() || app.move_session.active.is_some() {
        return Err("Move unavailable".into());
    }
    let d = app.dialog.as_ref().ok_or("missing Move dialog")?;
    let t = dialogs_move::triad(app, d).ok_or("no Move triad")?;
    let plane = match handle {
        Handle::Plane(i @ 0..=2) => Some(i),
        Handle::Ball => t.ball_plane(),
        _ => return Err("expected Move pair".into()),
    };
    let basis = if let Some(i) = plane {
        let (u, v) = Triad::plane_axes(i);
        [t.frame[u], t.frame[v]]
    } else {
        // Keep the grab's unit directions bit-for-bit. Normalizing them a
        // second time can change the exact panel text on oblique views.
        let [Some(u), Some(v)] = view_basis.ok_or("missing Move view basis")?.map(|axis| {
            let direction = axis.into();
            if cad_geom::vector::length_squared(direction) == 1.0 { Some(direction) } else { cad_geom::affine::directed_unit(direction) }
        }) else {
            return Err("invalid Move view basis".into());
        };
        [u.into(), v.into()]
    };
    let design = design(app);
    let same = app.move_session.pair.as_ref().is_some_and(|s| s.handle == handle && s.design == design && (s.edit.is_editing() || s.basis == basis));
    if !same {
        if editing(app, d) {
            return Err("Move is already being edited".into());
        }
        let declaration = fields::triad(app, d, &t, handle, basis).ok_or("unavailable Move pair")?;
        let pair = declaration.pair().ok_or("missing Move operation")?;
        let attempt = app.move_session.serial.checked_add(1).ok_or("Move capture exhausted")?;
        let canvas = declaration.canvas(attempt)?;
        let instance = InstanceEpoch { module: "tool".into(), instance: d.opened };
        let original = lengths(d).ok_or("missing Move offsets")?;
        let edit = EditSession::new(instance.clone(), &canvas, original.clone())?;
        let (set, _, _) = declaration.control();
        let Some(Motion::Translate { offsets, .. }) = set.operations.first().map(|op| &op.motion) else { return Err("invalid Move pair".into()) };
        let Kind::Move { rx, ry, rz, angle, .. } = &d.kind else { return Err("missing Move angles".into()) };
        app.move_session.pair = Some(Box::new(Session {
            description: Description { instance, canvas, pair, attempt },
            edit,
            original,
            handle,
            plane,
            basis,
            design,
            offsets: offsets.clone(),
            document: (app.session.uid, app.session.revision),
            mode: mode(d),
            copying: copying(d),
            picks: d.inputs.iter().map(|i| i.items.clone()).collect(),
            extra: support(d),
            angles: [rx, ry, rz, angle].map(Clone::clone),
        }));
        app.move_session.serial = attempt;
    }
    app.move_session.pair.as_ref().map(|s| &s.description).ok_or_else(|| "missing Move operation".into())
}

/// The immutable module description uses the operation selected on the
/// preceding input pass. It must not mint a revision while serializing.
pub fn current(app: &SolveApp) -> Option<&Description> {
    let s = app.move_session.pair.as_ref()?;
    (app.applying.is_none() && s.design == design(app) && s.matches(app, app.dialog.as_ref()?)).then_some(&s.description)
}

/// Dispatch the host stamp unchanged. A competing writer cannot cancel,
/// replace or complete somebody else's staging operation.
pub fn handle(app: &mut SolveApp, host: HostInstance, intent: Intent) -> Result<Outcome, Rejection> {
    prepare(app);
    if app.applying.is_some() || app.move_session.active.is_some() || app.move_session.pair.as_ref().is_some_and(|s| s.design != design(app)) {
        return Err(Rejection::Stale(Box::new(intent)));
    }
    let Some(mut s) = app.move_session.pair.take() else { return Err(Rejection::Stale(Box::new(intent))) };
    let route = &s.description.pair;
    let pair = PairEdit { operation: route.operation.clone(), accept: route.accept.clone(), cancel: route.cancel.clone(), current: route.current };
    let initial = pair.current;
    let result = s.edit.handle_pair(host, intent, pair, |draft, writes| {
        let mut values = initial;
        let mut updated = s.original.clone();
        for (field, value) in writes {
            let ValueData::Length(n) = value else { return Err("invalid Move pair value".into()) };
            let index = s.offsets.iter().position(|id| id == field).ok_or("unknown Move offset")?;
            values[index] = *n;
            // An axis-aligned pair already carries the absolute, validated
            // panel lengths. Keep the unedited partner's expression intact.
            if let Some(axis) = s.plane {
                let (u, v) = Triad::plane_axes(axis);
                let slot = if index == 0 { u } else { v };
                updated[slot] = crate::length_input::exact_model(&app.session.doc, *n);
            }
        }
        if s.plane.is_none() {
            // The free view disc instead supplies a displacement in its
            // captured basis. Resolve against the grab, never a live preview.
            let change = gizmo::change(s.handle, s.basis, Candidate::Translate(initial), Candidate::Translate(values)).ok_or("invalid Move delta")?;
            let mut next = app.dialog.clone().ok_or("missing Move dialog")?;
            replace(&mut next, &s.original);
            dialogs_move::apply_drag(app, &mut next, Drag { handle: s.handle, change, started: true, done: true }, true);
            updated = lengths(&next).ok_or("missing Move fields")?;
        }
        for (text, old) in updated.iter().zip(&s.original) {
            if text != old {
                crate::length_input::eval(&app.session.doc, text, solidcraft_engine::doc::expr::Kind::Length).map_err(|e| e.to_string())?;
            }
        }
        *draft = updated;
        Ok(())
    });
    if result.is_ok()
        && let Some(d) = app.dialog.as_mut()
    {
        replace(d, s.edit.draft());
    }
    if result.is_err() || s.edit.is_editing() {
        s.show_staged();
        app.move_session.pair = Some(s);
    }
    result
}

/// Release only this host's pending pair. Never restore over a newer target.
pub fn disconnect(app: &mut SolveApp, host: HostInstance) -> bool {
    prepare(app);
    let Some(s) = app.move_session.pair.as_mut() else { return false };
    if !s.edit.disconnect(host) {
        return false;
    }
    if let Some(d) = app.dialog.as_mut() {
        replace(d, s.edit.draft());
    }
    app.move_session.pair = None;
    true
}
