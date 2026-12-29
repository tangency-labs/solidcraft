//! Common host for draft-owned Surface placement controls.

use std::sync::Arc;

use cad_values::Vec3;
use egui::{Id, Painter, Pos2, Rect, Response, Ui};
use solidcraft_engine::Sel;
use solidcraft_manipulation::{Snap, SpanMap, surface::Scene};
use solidcraft_ui_intent::{
    Act, HostInstance, InstanceEpoch, Intent, IntentQueue, Node, NodeId, NodeKind, Phase, PointerPrecision, ValueData,
    manipulation::{EditSession, surface},
};
use solidcraft_ui_kit::manipulations::{Editor, HandleStyle, Label, LabelLayout, Overlay};

use crate::{
    SolveApp,
    dialogs::Dialog,
    viewport::Proj,
    viewport_manipulation::{
        Index, Key, Owner, Press,
        input::{Input, Navigation, Route, Router},
    },
};

pub(super) struct Controls {
    pub instance: InstanceEpoch,
    pub canvas: Node,
    pub scene: Arc<Scene>,
    pub surface: surface::Motion,
    pub initial: surface::Location,
    pub position: &'static str,
    pub turn: Option<Turn>,
    pub span: Option<Span>,
}

pub(super) struct Turn {
    pub operation: &'static str,
    pub field: &'static str,
    pub zero: [f64; 3],
}

pub(super) struct Span {
    pub operation: &'static str,
    pub field: &'static str,
    /// This span edits the same value as the dialog's existing primary arrow.
    pub replaces_primary: bool,
}

impl Controls {
    pub(super) fn field(&self, path: &str) -> Option<&Node> {
        let NodeKind::Canvas { fallback, .. } = &self.canvas.kind else { return None };
        let NodeKind::Group { children, .. } = &fallback.kind else { return None };
        children.iter().find(|field| field.id.as_str() == path)
    }

    pub(super) fn key(&self, operation: &str) -> Option<Key> {
        Some(Key { instance: self.instance.clone(), canvas: self.canvas.id.clone(), operation: NodeId::new(operation).ok()? })
    }

    fn label(&self, operation: &str) -> Option<String> {
        let path = if operation == self.position {
            self.surface.binding.support.as_str()
        } else if let Some(turn) = self.turn.as_ref().filter(|turn| turn.operation == operation) {
            turn.field
        } else {
            self.span.as_ref().filter(|span| span.operation == operation)?.field
        };
        let NodeKind::Value(value) = &self.field(path)?.kind else { return None };
        value.label.as_ref().map(solidcraft_ui_kit::present::resolve)
    }
}

/// Consumers supply a description and the part of the Dialog they own.
pub(super) trait Tool {
    fn controls(&self) -> &Controls;
    fn matches(&self, app: &SolveApp, dialog: &Dialog) -> bool;
    fn same_draft(&self, a: &Dialog, b: &Dialog) -> bool;
    fn copy_draft(&self, from: &Dialog, to: &mut Dialog);
    fn reduce(
        &self,
        app: &SolveApp,
        dialog: &mut Dialog,
        writes: &[(NodeId, ValueData)],
        location: Option<&surface::Location>,
        drag: Option<(bool, f64)>,
    ) -> Result<(), String>;
    /// Read live values from the published preview, not the capture-start nodes.
    fn reading(&self, app: &SolveApp, dialog: &Dialog, operation: &str) -> Option<String>;
    fn footprint(&self, app: &SolveApp, dialog: &Dialog) -> Vec<Vec3>;
}

pub(super) struct Provider {
    pub describe: fn(&SolveApp, &Dialog, u64) -> Option<Box<dyn Tool>>,
    pub pick: fn(&SolveApp, &mut Dialog, &Sel, usize) -> bool,
}

const PROVIDERS: &[Provider] = &[super::rest::PROVIDER];

/// Give the placement owner the first opportunity to validate an explicit
/// support pick before the legacy tool selection handler changes the draft.
pub(crate) fn pick(app: &SolveApp, dialog: &mut Dialog, selected: &Sel, input: usize) -> bool {
    PROVIDERS.iter().any(|provider| (provider.pick)(app, dialog, selected, input))
}

pub(crate) struct State {
    pub(super) view: Id,
    pub(super) design: u64,
    session: u64,
    tool: Box<dyn Tool>,
    pub(super) index: Index,
    router: Router,
    queue: IntentQueue,
    pub(super) edit: EditSession<Dialog>,
    last: Dialog,
    reading_editor: Option<Editor>,
    overlay: Overlay,
}

impl State {
    pub(super) fn new(app: &SolveApp, proj: &Proj, view: Id, design: u64, revision: u64) -> Option<Self> {
        let d = app.dialog.as_ref()?;
        let tool = PROVIDERS.iter().find_map(|provider| (provider.describe)(app, d, revision))?;
        let controls = tool.controls();
        let index = Self::index(controls, proj, view, handle_style())?;
        let last = d.clone();
        let edit = EditSession::new(controls.instance.clone(), &controls.canvas, last.clone()).ok()?;
        Some(Self {
            view,
            design,
            session: app.session.uid,
            tool,
            index,
            router: Router::new(view, design),
            queue: IntentQueue::new(),
            edit,
            last,
            reading_editor: None,
            overlay: Overlay::inline(Id::unique("sc_canvas_value")),
        })
    }

    pub(super) fn controls(&self) -> &Controls {
        self.tool.controls()
    }

    pub(super) fn index(controls: &Controls, proj: &Proj, view: Id, style: HandleStyle) -> Option<Index> {
        let mut index = Index::with_handle_style(view, *proj, style);
        index.add(&controls.instance, &controls.canvas).ok()?;
        let support = controls.key(controls.position)?;
        index.surface(&support, Arc::clone(&controls.scene)).ok()?;
        if let Some(turn) = &controls.turn {
            let key = controls.key(turn.operation)?;
            index.turn_zero(&key, turn.zero).ok()?;
            index.separate_turn_from_surface(&key, &support);
        }
        if let Some(span) = &controls.span {
            let key = controls.key(span.operation)?;
            if index.span(&key, SpanMap::new(1.0, 0.0)?, |_, _, _| false, None, |_| None).is_ok() {
                index.separate_span_from_surface(&key, &support);
            }
        }
        index.marks().any(|(key, _)| key.operation.as_str() == controls.position).then_some(())?;
        Some(index)
    }

    fn matches_dialog(&self, app: &SolveApp, d: &Dialog) -> bool {
        self.session == app.session.uid
            && self.controls().scene.revision.model == app.session.revision
            && self.controls().instance.instance == d.opened
            && self.tool.matches(app, d)
    }

    fn same_opening(&self, app: &SolveApp) -> bool {
        app.dialog.as_ref().is_some_and(|d| self.matches_dialog(app, d))
    }

    fn active(&self) -> bool {
        self.router.drag().is_some() || self.router.pending_key().is_some()
    }

    pub(super) fn dispatch(&mut self, app: &SolveApp, host: HostInstance, intent: Intent, free: bool, step: f64) -> Result<(), String> {
        let controls = self.tool.controls();
        let binding = &controls.surface.binding;
        let operation = controls.key(controls.position).ok_or("missing Surface operation")?.operation;
        let actions = binding.actions(self.edit.attempt_revision()).map_err(|e| e.to_string())?;
        let exact_surface = actions.contains(&intent.node) || binding.coordinates.contains(&intent.node) || binding.support == intent.node;
        let exact = matches!(intent.act, Act::SetAt { .. });
        let reduce = |draft: &mut Dialog, values: &[(NodeId, ValueData)], location: Option<&surface::Location>| {
            self.tool.reduce(app, draft, values, location, (!exact).then_some((free, step)))
        };
        let outcome = if exact_surface {
            let current = controls.initial.clone();
            self.edit.handle_surface(host, intent, &operation, current, |draft, writes, location| reduce(draft, writes, Some(location)))
        } else {
            self.edit.handle_with_surface(host, intent, reduce)
        };
        outcome.map(|_| ()).map_err(|e| format!("{e:?}"))
    }

    fn publish(&mut self, app: &mut SolveApp) {
        if !self.tool.same_draft(&self.last, self.edit.draft()) {
            self.last = self.edit.draft().clone();
            if let Some(d) = app.dialog.as_mut() {
                self.tool.copy_draft(&self.last, d);
            }
        }
    }

    fn discard(&mut self, app: &mut SolveApp) {
        let _ = self.router.cancel();
        if self.same_opening(app) && app.dialog.as_ref().is_some_and(|d| self.tool.same_draft(d, &self.last)) {
            self.edit.disconnect(HostInstance::default());
            self.publish(app);
        }
    }
}

pub(crate) fn can_apply(app: &SolveApp, d: &Dialog) -> bool {
    app.viewport.surface_placement.as_ref().is_none_or(|state| state.controls().instance.instance != d.opened || state.edit.can_apply())
}

pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let Some(mut state) = app.viewport.surface_placement.take() else { return false };
    let active = state.active() || state.router.has_next_press() || state.reading_editor.is_some();
    state.discard(app);
    active
}

pub(crate) fn hit(app: &SolveApp, view: Id, point: Pos2, precision: PointerPrecision) -> bool {
    app.viewport.surface_placement.as_ref().is_some_and(|s| {
        s.view == view && s.same_opening(app) && !s.index.hits(Press { view, point, precision, owner: Owner::Primary }, |_| true).is_empty()
    })
}

/// Each consumer can keep its legacy controls available until a shared
/// replacement can actually be presented in this view.
pub(super) fn position_available(app: &SolveApp, d: &Dialog) -> bool {
    app.viewport
        .surface_placement
        .as_ref()
        .is_some_and(|state| state.matches_dialog(app, d) && state.index.marks().any(|(key, _)| key.operation.as_str() == state.controls().position))
}

pub(crate) fn replaces_primary(app: &SolveApp, d: &Dialog) -> bool {
    app.viewport.surface_placement.as_ref().is_some_and(|state| {
        state.matches_dialog(app, d)
            && state
                .controls()
                .span
                .as_ref()
                .is_some_and(|span| span.replaces_primary && state.index.marks().any(|(key, _)| key.operation.as_str() == span.operation))
    })
}

pub(super) fn handle_style() -> HandleStyle {
    HandleStyle::themed(&solidcraft_theme::Tokens::get())
}

pub(crate) fn obstacles(app: &SolveApp, d: &Dialog) -> Vec<Rect> {
    app.viewport
        .surface_placement
        .as_ref()
        .filter(|s| s.matches_dialog(app, d))
        .map_or_else(Vec::new, |s| s.index.obstacles(s.router.drag(), PointerPrecision::Coarse))
}

/// The fallback arrow keeps its existing press arbitration at shared grips.
pub(crate) fn arrow_yield_areas(app: &SolveApp, d: &Dialog) -> Vec<Rect> {
    app.viewport
        .surface_placement
        .as_ref()
        .filter(|s| s.matches_dialog(app, d))
        .into_iter()
        .flat_map(|s| s.index.marks())
        .filter_map(|(_, mark)| mark.grip().map(super::hit_area))
        .collect()
}

pub(crate) fn route(app: &mut SolveApp, ui: &Ui, response: &Response, proj: &Proj, camera: Navigation, pressed: bool) -> bool {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if design != crate::view_windows::focused_view(app) || app.viewport.card || !crate::view_windows::shows_tool(app) {
        if app.viewport.surface_placement.as_ref().is_some_and(|s| s.design == design) {
            cancel(app);
        }
        return false;
    }
    let previous = app.viewport.surface_placement.take();
    if app.applying.is_some() || app.dialog.is_none() {
        if let Some(mut previous) = previous {
            previous.discard(app);
        }
        return false;
    }
    let mut state = match previous {
        Some(mut state)
            if !state.same_opening(app)
                || state.view != response.id
                || state.design != design
                || app.dialog.as_ref().is_none_or(|d| !state.tool.same_draft(d, &state.last)) =>
        {
            state.discard(app);
            return false;
        }
        Some(state) if state.active() || state.router.has_next_press() => state,
        Some(mut state) => {
            let Some(index) = State::index(state.controls(), proj, response.id, handle_style()) else { return false };
            state.index = index;
            state
        }
        None => {
            let Some(state) = State::new(app, proj, response.id, design, 0) else { return false };
            state
        }
    };
    if state.active() && ui.input(|i| i.key_pressed(egui::Key::Escape)) && !egui::Popup::is_any_open(ui.ctx()) {
        state.discard(app);
        app.esc_handled = true;
        return true;
    }
    // A grip takes focus from the placement dialog's fields. The primary
    // canvas field has its own ID and is not recorded in Dialog::value_focus.
    let starts_on_grip = pressed
        && response.is_pointer_button_down_on()
        && ui.input(|i| i.pointer.press_origin()).is_some_and(|point| {
            let press = Press {
                view: response.id,
                point,
                precision: crate::viewport_manipulation::input::press_precision(app, ui, point),
                owner: Owner::Primary,
            };
            !state.index.hits(press, |_| true).is_empty()
        });
    if (starts_on_grip || state.active())
        && let Some(field) = crate::ui_kit::focused_value_field(ui.ctx())
        && (field == Id::unique("sc_canvas_value") || app.dialog.as_ref().and_then(Dialog::value_focus) == Some(field))
    {
        ui.ctx().memory_mut(|m| m.surrender_focus(field));
    }
    let host = HostInstance::default();
    let sink = state.queue.sink(host);
    let step = crate::canvas::snap_step(app.cam.half_height());
    let free = ui.input(|i| crate::prefs::manipulator_free_held(app, i.modifiers));
    let input = Input { app, ui, surface: response, camera, sink: &sink, snap: Snap::Free };
    let routed = state.router.route(&state.index, &input, ui.ctx().cumulative_frame_nr(), |_| true).and_then(|route| {
        if matches!(route, Route::Pending) && state.router.pending_key().is_some() {
            state.router.finish_pending(&state.index, app, &sink, input.snap, |_| true)
        } else {
            Ok(route)
        }
    });
    let used = match routed {
        Ok(Route::Pass) => false,
        Ok(Route::Exact(key)) => {
            focus(app, &mut state, &key);
            true
        }
        Ok(Route::Choose(list)) => {
            let press = Press { view: response.id, point: list.point, owner: Owner::Primary, precision: list.precision };
            let marks = list.marks.into_iter().filter_map(|key| state.controls().label(key.operation.as_str()).map(|name| (key, name))).collect();
            let held = crate::tool_modifiers::Held::from_modifiers(ui.input(|i| i.modifiers));
            crate::select_other::open_handles(
                app,
                press,
                held,
                state.edit.revision(),
                marks,
                (list.model, list.total),
                crate::select_other::HandleActions { available, activate },
            );
            true
        }
        Ok(Route::Live(_) | Route::Commit(_)) => {
            state.reading_editor = None;
            crate::tool_modifiers::set_manipulator_dragging(true);
            true
        }
        Ok(_) => true,
        Err(_) => {
            state.discard(app);
            return true;
        }
    };
    for event in state.queue.drain() {
        if state.dispatch(app, event.host, event.intent, free, step).is_err() {
            state.discard(app);
            return true;
        }
    }
    state.publish(app);
    if !state.active()
        && !state.router.has_next_press()
        && used
        && state.reading_editor.is_none()
        && let Some(settled) = State::new(app, proj, response.id, design, state.edit.revision())
    {
        state = settled;
    }
    app.viewport.surface_placement = Some(state);
    used
}

fn focus(app: &mut SolveApp, state: &mut State, key: &Key) {
    let controls = state.tool.controls();
    let operation = key.operation.as_str();
    if let Some(span) = controls.span.as_ref().filter(|s| s.replaces_primary && s.operation == operation) {
        open_reading(app, controls, span.field, &mut state.reading_editor);
    } else if let Some(turn) = controls.turn.as_ref().filter(|t| t.operation == operation) {
        open_reading(app, controls, turn.field, &mut state.reading_editor);
    }
}

fn open_reading(app: &mut SolveApp, controls: &Controls, field: &str, editor: &mut Option<Editor>) {
    let Some(dialog) = app.dialog.as_mut() else { return };
    // A viewport press normally restores the previous dialog field after
    // release. Here the press explicitly picked a different keyboard owner.
    dialog.restore_value_focus = false;
    dialog.focus = false;
    *editor = controls.field(field).and_then(|node| Editor::open(&controls.instance, node));
    if controls.span.as_ref().is_some_and(|span| span.replaces_primary && span.field == field)
        && let Some(edit) = editor
        && let Some((_, _, source)) = dialog.primary()
    {
        let unit = crate::length_input::unit(&app.session.doc);
        // Keep expressions intact. A plain number already has its design
        // unit in the fixed suffix, outside the editable text.
        let number = source.trim().strip_suffix(unit).map(str::trim_end).filter(|s| s.parse::<f64>().is_ok());
        edit.text = number.unwrap_or(source).to_owned();
    }
}

fn available(app: &SolveApp, press: Press, revision: u64, key: &Key) -> bool {
    app.viewport
        .surface_placement
        .as_ref()
        .is_some_and(|s| s.same_opening(app) && !s.active() && s.edit.revision() == revision && s.index.hits(press, |_| true).contains(&key))
}

fn activate(app: &mut SolveApp, ctx: &egui::Context, press: Press, revision: u64, key: &Key) {
    if available(app, press, revision, key)
        && let Some(mut state) = app.viewport.surface_placement.take()
    {
        focus(app, &mut state, key);
        app.viewport.surface_placement = Some(state);
        ctx.request_repaint();
    }
}

pub(crate) fn paint(app: &mut SolveApp, ui: &mut Ui, painter: &Painter, proj: &Proj, view: Id) {
    if !app.viewport.surface_placement.as_ref().is_some_and(|state| state.view == view && state.same_opening(app)) {
        return;
    }
    let Some(state) = app.viewport.surface_placement.take() else { return };
    let drag = state.router.drag();
    let hovered = ui.input(|i| i.pointer.hover_pos()).and_then(|point| {
        state.index.hits(Press { view: state.view, point, precision: PointerPrecision::Fine, owner: Owner::Primary }, |_| true).into_iter().next()
    });
    if drag.is_some()
        && let Some(d) = &app.dialog
        && let Some(points) = state.tool.footprint(app, d).into_iter().map(|p| proj.to_screen(p)).collect::<Option<Vec<_>>>()
        && points.len() >= 3
    {
        super::look::footprint(painter, &points, &solidcraft_theme::Tokens::get());
    }
    state.index.paint(painter, crate::select_other::hovered_handle(app).or(hovered), drag);
    for (key, mark) in state.index.marks() {
        let name = key.operation.as_str().replace('/', ":");
        let mark = drag.filter(|d| d.active_key() == Some(key)).map_or(mark, |d| d.mark());
        if let Some(grip) = mark.grip() {
            crate::scenario::publish_handle(&name, grip);
        }
    }
    app.viewport.surface_placement = Some(state);
}

/// Called after the canvas field is laid out. A pinned or focused primary
/// editor owns its actual rectangle, even on the first frame after a resize.
pub(crate) fn readings(app: &mut SolveApp, ui: &mut Ui, proj: &Proj, primary: Option<Rect>) {
    let Some(dialog) = app.dialog.as_ref() else { return };
    if !app.viewport.surface_placement.as_ref().is_some_and(|s| s.same_opening(app)) {
        return;
    }
    let Some(mut state) = app.viewport.surface_placement.take() else { return };
    let view = state.view;
    let drag = state.router.drag();
    let controls = state.tool.controls();
    let mut items = Vec::new();
    for (key, mark) in state.index.marks() {
        let operation = key.operation.as_str();
        let path = if let Some(turn) = controls.turn.as_ref().filter(|turn| turn.operation == operation) {
            turn.field
        } else if let Some(span) = controls.span.as_ref().filter(|span| span.operation == operation) {
            if span.replaces_primary && primary.is_some() {
                continue;
            }
            span.field
        } else {
            continue;
        };
        let mark = drag.filter(|d| d.active_key() == Some(key)).map_or(mark, |d| d.mark());
        if let (Some(anchor), Some(field), Some(text)) = (mark.grip(), controls.field(path), state.tool.reading(app, dialog, operation)) {
            items.push((field, mark.pivot(), anchor, text));
        }
    }
    let labels: Vec<_> = items.iter().map(|(field, pivot, anchor, text)| Label { field, pivot: *pivot, anchor: *anchor, text }).collect();
    let mut layout = LabelLayout::new(ui.clip_rect(), solidcraft_theme::Tokens::get().space_2);
    for bounds in state.index.obstacles(drag, PointerPrecision::Coarse) {
        layout.reserve(bounds);
    }
    for rect in primary.into_iter().chain(app.viewport.dialog_rect) {
        layout.reserve(rect);
    }
    if let Some(usable) = app.viewport.layout.as_ref().and_then(|l| l.usable.as_ref()) {
        for obstacle in &usable.obstacles {
            layout.reserve_panel(crate::panel_runtime::egui_rect(*obstacle));
        }
    }
    let response = state.overlay.show_with_layout(ui, &controls.instance, None, &labels, state.reading_editor.as_mut(), &mut layout);
    for (field, value) in &response.values {
        crate::scenario::publish_handle(&field.as_str().replace('/', ":"), value.rect.center());
    }
    if drag.is_none() {
        let clicked = response.values.iter().find(|(_, response)| response.clicked()).map(|(id, _)| id.clone());
        if let Some(editor) = state.reading_editor.take() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                app.esc_handled = true;
            } else if let Some(input) = response.editor {
                if input.lost_focus() || clicked.is_some() {
                    let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                    if commit_reading(app, &mut state, ui.ctx(), &editor) {
                        if let Some(settled) = State::new(app, proj, view, state.design, state.edit.revision()) {
                            state = settled;
                        }
                    } else if enter {
                        input.request_focus();
                        state.reading_editor = Some(editor);
                    }
                } else {
                    state.reading_editor = Some(editor);
                }
            }
        }
        if let Some(id) = clicked {
            open_reading(app, state.tool.controls(), id.as_str(), &mut state.reading_editor);
            ui.ctx().request_repaint();
        }
    }
    app.viewport.surface_placement = Some(state);
}

fn commit_reading(app: &mut SolveApp, state: &mut State, ctx: &egui::Context, editor: &Editor) -> bool {
    let controls = state.controls();
    let primary = controls.span.as_ref().is_some_and(|span| span.replaces_primary && span.field == editor.field().as_str());
    let Some(mut intent) = editor.intent(ctx, Phase::Commit) else { return false };
    let mut expression = None;
    if primary {
        let kind = solidcraft_engine::doc::expr::Kind::Length;
        let doc = &app.session.doc;
        let Ok(mm) = crate::length_input::eval(doc, &editor.text, kind) else { return false };
        if let Act::SetAt { value, .. } = &mut intent.act {
            *value = ValueData::Length(mm);
        }
        expression = Some(crate::length_input::expression(doc, &editor.text, kind));
    }
    if state.dispatch(app, HostInstance::default(), intent, true, 1.0).is_err() {
        return false;
    }
    state.publish(app);
    // Keep the formula that drove the validated length, just as the dialog does.
    if let Some(expression) = expression
        && let Some((_, _, source)) = app.dialog.as_mut().and_then(Dialog::primary)
    {
        *source = expression;
    }
    true
}
