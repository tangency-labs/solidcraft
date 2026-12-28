//! Joint rest fields in the active tool. Selection and drive belong to
//! different controllers. A grip edits the same transaction as the panel.
use crate::viewport_manipulation::{
    Index, Key, Owner, Press,
    input::{Input, Navigation, Route, Router},
};
use crate::{
    SolveApp, joint_session as session,
    select_other::{self, HandleActions},
    viewport::Proj,
};
use egui::{Context, Id, Painter, Response, Ui};
use solidcraft_manipulation::Snap;
use solidcraft_ui_intent::{
    InstanceEpoch, Node, NodeKind, PointerPrecision, Text, ValueData,
    manipulation::{Candidate, Motion},
};
use solidcraft_ui_kit::manipulations::{Label, Overlay};

pub(crate) struct State {
    instance: InstanceEpoch,
    view: Id,
    design: u64,
    node: Node,
    index: Index,
    router: Router,
    overlay: Overlay,
    live: Option<Candidate>,
}

impl State {
    fn new(app: &SolveApp, proj: &Proj, view: Id, design: u64) -> Option<Self> {
        let (instance, node, zeros) = session::offsets(app)?;
        let mut index = Index::new(view, *proj);
        index.add(&instance, &node).ok()?;
        for (operation, zero) in zeros {
            let key = Key { instance: instance.clone(), canvas: node.id.clone(), operation };
            if index.motion(&key).is_some() {
                index.turn_zero(&key, zero).ok()?;
            }
        }
        Some(Self { instance, view, design, node, index, router: Router::new(view, design), overlay: Overlay::default(), live: None })
    }

    fn key(&self) -> Option<&Key> {
        self.router.pending_key().or_else(|| self.router.drag()?.active_key())
    }

    fn primary(&self, key: &Key) -> Option<&Node> {
        let id = match self.index.motion(key)? {
            Motion::Span { length, .. } => length,
            Motion::Turn { angle, .. } => angle,
            Motion::Surface(_) | Motion::Translate { .. } => return None,
        };
        let NodeKind::Canvas { fallback, .. } = &self.node.kind else { return None };
        let NodeKind::Group { children, .. } = &fallback.kind else { return None };
        children.iter().find(|f| f.id == *id)
    }

    fn revision(&self, key: &Key) -> Option<u64> {
        let NodeKind::Value(v) = &self.primary(key)?.kind else { return None };
        Some(v.revision)
    }

    fn label(&self, key: &Key) -> Option<String> {
        let NodeKind::Value(v) = &self.primary(key)?.kind else { return None };
        let Text::User(text) = v.label.as_ref()? else { return None };
        Some(text.clone())
    }

    fn input(&mut self, app: &mut SolveApp, ui: &Ui, surface: &Response, camera: Navigation, pressed: bool) -> Result<bool, String> {
        let ctx = ui.ctx();
        if pressed
            && surface.is_pointer_button_down_on()
            && let Some(point) = ui.input(|i| i.pointer.press_origin())
            && let Some(id) = crate::ui_kit::focused_value_field(ctx)
            && app.dialog.as_ref().and_then(|d| d.value_focus()) == Some(id)
        {
            let press = Press {
                view: self.view,
                point,
                owner: Owner::Primary,
                precision: crate::viewport_manipulation::input::press_precision(app, ui, point),
            };
            if !self.index.hits(press, |_| true).is_empty() {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        let was_active = self.key().is_some();
        let step = crate::canvas::snap_step(app.cam.half_height());
        let snap = |key: Option<&Key>| {
            let angle = key.and_then(|k| self.index.motion(k)).is_some_and(|m| matches!(m, Motion::Turn { .. }));
            Snap::Step(if angle { 1f64.to_radians() } else { step })
        };
        let sink = session::sink(app);
        let input = Input { app, ui, surface, camera, sink: &sink, snap: snap(self.key()) };
        let route = self.router.route(&self.index, &input, ctx.cumulative_frame_nr(), |_| true)?;
        let route = if matches!(route, Route::Pending) && !was_active && self.router.pending_key().is_some() {
            session::open(app, &self.node)?;
            let policy = snap(self.key());
            self.router.finish_pending(&self.index, app, &session::sink(app), policy, |_| true)?
        } else {
            route
        };
        match route {
            Route::Pass => return Ok(false),
            Route::Pending => {}
            Route::Cancelled => {
                if was_active {
                    session::cancel(app)
                }
            }
            Route::Exact(key) => {
                if was_active {
                    session::cancel(app)
                }
                session::focus(app, &key.operation);
            }
            Route::Choose(list) => {
                let revision = list.marks.first().and_then(|k| self.revision(k)).ok_or("missing joint revision")?;
                let marks =
                    list.marks.into_iter().map(|k| self.label(&k).map(|name| (k, name))).collect::<Option<Vec<_>>>().ok_or("missing joint label")?;
                let held = crate::tool_modifiers::Held::from_modifiers(ui.input(|i| i.modifiers));
                let press = Press { view: self.view, point: list.point, owner: Owner::Primary, precision: list.precision };
                select_other::open_handles(app, press, held, revision, marks, (list.model, list.total), HandleActions { available, activate });
            }
            Route::Live(value) | Route::Commit(value) => {
                self.live = Some(value);
                session::flush(app)?;
                // Undo observes this flag next frame. A successful Down,
                // move and Up batch has already released its capture.
                crate::tool_modifiers::set_manipulator_dragging(true);
            }
        }
        Ok(true)
    }
}

fn current_view(app: &SolveApp, state: &State, view: Id) -> bool {
    state.view == view
        && state.design == crate::view_windows::focused_view(app)
        && state.design == app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id)
        && session::instance(app).as_ref() == Some(&state.instance)
        && !app.viewport.card
        && crate::view_windows::shows_tool(app)
        && app.applying.is_none()
}

/// Navigation checks the last painted grips before assigning an empty-space orbit.
pub(crate) fn hit(app: &SolveApp, view: Id, point: egui::Pos2, precision: PointerPrecision) -> bool {
    let Some(state) = app.viewport.joint_offsets.as_ref() else { return false };
    let press = Press { view, point, owner: Owner::Primary, precision };
    current_view(app, state, view) && !state.index.hits(press, |_| true).is_empty()
}

fn available(app: &SolveApp, press: Press, revision: u64, key: &Key) -> bool {
    let Some(state) = app.viewport.joint_offsets.as_ref() else { return false };
    let Some(rect) = app.viewport.rect else { return false };
    current_view(app, state, press.view)
        && state.instance == key.instance
        && state.revision(key) == Some(revision)
        && state.key().is_none()
        && !crate::shell::covered(app, press.point)
        && !crate::canvas::owns_pointer(app, &crate::viewport::projection(app, rect), press.point)
        && state.index.hits(press, |_| true).contains(&key)
}

fn activate(app: &mut SolveApp, ctx: &Context, press: Press, revision: u64, key: &Key) {
    if available(app, press, revision, key) {
        session::focus(app, &key.operation);
        ctx.request_repaint();
    }
}

pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let Some(mut old) = app.viewport.joint_offsets.take() else { return false };
    if old.key().is_none() && !old.router.has_next_press() {
        return false;
    }
    let _ = old.router.cancel();
    session::cancel(app);
    true
}

pub(crate) fn route(app: &mut SolveApp, ui: &Ui, surface: &Response, proj: &Proj, camera: Navigation, pressed: bool) -> bool {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    let view = surface.id;
    let focused = crate::view_windows::focused_view(app);
    if app.viewport.joint_offsets.as_ref().is_some_and(|s| s.design != focused) {
        cancel(app);
    }
    if design != focused {
        return false;
    }
    if app.viewport.card || !crate::view_windows::shows_tool(app) {
        cancel(app);
        return false;
    }
    let current = session::instance(app);
    if app.viewport.joint_offsets.as_ref().is_some_and(|s| s.view != view || Some(&s.instance) != current.as_ref() || app.applying.is_some()) {
        cancel(app);
    }
    if current.is_none() || app.applying.is_some() {
        return false;
    }
    let mut previous = app.viewport.joint_offsets.take();
    if previous.as_ref().is_none_or(|s| s.key().is_none()) {
        let Some(mut fresh) = State::new(app, proj, view, design) else { return false };
        if let Some(old) = previous {
            if old.router.has_next_press() {
                fresh.router = old.router;
            }
            fresh.overlay = old.overlay
        }
        previous = Some(fresh);
    }
    let Some(mut state) = previous else { return false };
    let Ok(used) = state.input(app, ui, surface, camera, pressed) else {
        let _ = state.router.cancel();
        session::cancel(app);
        return true;
    };
    if used && state.key().is_none() {
        let Some(mut fresh) = State::new(app, proj, view, design) else { return used };
        if state.router.has_next_press() {
            fresh.router = state.router;
        }
        fresh.overlay = state.overlay;
        state = fresh;
    }
    app.viewport.joint_offsets = Some(state);
    used
}

/// A linked or clipped lateral driver still needs its passive direction
/// arrow even when other grips are visible in this view.
pub(crate) fn lateral_grips(app: &SolveApp) -> [bool; 2] {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    let Some(state) = app.viewport.joint_offsets.as_ref().filter(|s| s.design == design) else { return [false; 2] };
    ["tool/rest_x", "tool/rest_y"].map(|id| state.index.marks().any(|(key, _)| key.operation.as_str() == id))
}

pub(crate) fn paint(app: &mut SolveApp, ui: &mut Ui, painter: &Painter, view: Id) {
    let Some(mut state) = app.viewport.joint_offsets.take() else { return };
    if state.view != view || session::instance(app).as_ref() != Some(&state.instance) {
        app.viewport.joint_offsets = Some(state);
        return;
    }
    let hover = ui.input(|i| i.pointer.hover_pos()).and_then(|point| {
        let press = Press { view, point, owner: Owner::Primary, precision: PointerPrecision::Fine };
        state.index.hits(press, |_| true).into_iter().next()
    });
    let drag = state.router.drag();
    let active = drag.and_then(|d| d.active_key());
    let hovered = select_other::hovered_handle(app).or(hover);
    state.index.paint(painter, hovered, drag);
    let mut overlay = std::mem::take(&mut state.overlay);
    let mut items = Vec::new();
    let mut protected = None;
    for (key, mark) in state.index.marks() {
        let moving = active == Some(key);
        let mark = if moving { drag.map_or(mark, |d| d.mark()) } else { mark };
        let Some(anchor) = mark.grip() else { continue };
        crate::scenario::publish_handle(key.operation.as_str(), anchor);
        if moving || (active.is_none() && hovered == Some(key)) {
            protected = Some((anchor, PointerPrecision::Fine));
        }
        let Some(field) = state.primary(key) else { continue };
        let NodeKind::Value(v) = &field.kind else { continue };
        let candidate = if moving { state.live.as_ref() } else { None };
        let value = match &v.value {
            ValueData::Length(n) => crate::canvas::format_len(&app.session.doc, if let Some(Candidate::Span(x)) = candidate { *x } else { *n }),
            ValueData::Angle(n) => format!("{:+.1}°", if let Some(Candidate::Turn(x)) = candidate { *x } else { *n }.to_degrees()),
            _ => continue,
        };
        items.push((field, key, mark.pivot(), anchor, value));
    }
    if crate::canvas::boxes_shown(ui.ctx()) {
        let labels: Vec<_> = items.iter().map(|(field, _, pivot, anchor, text)| Label { field, pivot: *pivot, anchor: *anchor, text }).collect();
        let response = overlay.show(ui, &state.instance, protected, &labels, None);
        if state.key().is_none()
            && let Some((id, _)) = response.values.iter().find(|(_, r)| r.clicked())
            && let Some((_, key, ..)) = items.iter().find(|(f, ..)| f.id == *id)
        {
            session::focus(app, &key.operation);
        }
    }
    state.overlay = overlay;
    app.viewport.joint_offsets = Some(state);
}
