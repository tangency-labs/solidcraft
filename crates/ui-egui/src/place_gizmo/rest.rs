//! Rest owns the placement draft. The shared viewport resolves and presents
//! Surface, Turn and Span, and EditSession owns their capture and rollback.

use std::{collections::BTreeSet, fmt::Write as _, sync::Arc};

use cad_values::Vec3;
use egui::{Id, Painter, Pos2, Rect, Response, Ui};
use serde_json::Value;
use solidcraft_engine::{Sel, doc::expr::Kind as ValueKind};
use solidcraft_manipulation::{
    Snap, SpanMap,
    surface::{Face, Scene},
};
use solidcraft_ui_intent::{
    Act, Action, ActionRef, Availability, Cardinality, ChoiceOption, CommitPolicy, GroupPurpose, Hints, HostInstance, InstanceEpoch, Intent,
    IntentQueue, Node, NodeId, NodeKind, Phase, PointerPrecision, Text, UiAction, ValueData, ValueNode, ValueType,
    manipulation::{Binding, Datum, EditSession, Frame, ManipulationSet, Motion, Operation, TurnDomain, surface},
};

use solidcraft_ui_kit::manipulations::{Editor, Label, Overlay};

use super::{angle_of, axes, circle, dir_at, len, pt, pulled, rect, vec3_of};
use crate::viewport_manipulation::{
    Index, Key, Owner, Press,
    input::{Input, Navigation, Route, Router},
};
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    dialogs_plastic::Pl,
    viewport::Proj,
};

const MODULE: &str = "rest";
const POSITION: &str = "rest/position";
const ROTATE: &str = "rest/rotate";
const HEIGHT: &str = "rest/height";
const MIN_HEIGHT: f64 = 0.01;
const STEP_DEG: f64 = 5.0;

pub(crate) fn enabled(app: &SolveApp, dialog: &Dialog) -> bool {
    super::on(app) && matches!(dialog.kind, Kind::Plastic(Pl::Rest { .. }))
}

fn angle(d: &Dialog, n: Vec3) -> f64 {
    d.extra.get("along").and_then(vec3_of).map_or(0.0, |a| angle_of(a, n)).rem_euclid(std::f64::consts::TAU)
}

/// The pad's footprint: a circle of the diameter, or the rectangle of the length along `along`
/// and the width across it.
fn footprint(app: &SolveApp, d: &Dialog, base: Vec3, n: Vec3) -> Vec<Vec3> {
    let Kind::Plastic(Pl::Rest { round, diameter, width, length, .. }) = &d.kind else { return Vec::new() };
    if *round {
        circle(base, n, len(app, diameter) * 0.5)
    } else {
        rect(base, n, dir_at(n, angle(d, n)), len(app, length) * 0.5, len(app, width) * 0.5)
    }
}

fn node(path: &str, kind: NodeKind) -> Option<Node> {
    Some(Node { id: NodeId::new(path).ok()?, kind, hints: Hints::default() })
}

fn value(path: &str, label: &str, ty: ValueType, value: ValueData, revision: u64) -> Option<Node> {
    node(
        path,
        NodeKind::Value(ValueNode {
            label: Some(Text::User(label.into())),
            ty,
            value,
            revision,
            availability: Availability::Enabled,
            commit: CommitPolicy::OnSubmit,
            help: None,
        }),
    )
}

/// Encode the body's stable name and named topology without interpreting
/// arbitrary model text as an intent path.
fn model_id(prefix: &str, name: &str) -> Option<NodeId> {
    let mut path = String::from(prefix);
    for byte in name.bytes() {
        write!(path, "{byte:02x}").ok()?;
    }
    NodeId::new(path).ok()
}

struct Support {
    body: String,
    label: String,
    face: Face,
}

fn supports(app: &SolveApp, body: &str, index: usize) -> Option<Vec<Support>> {
    let world = crate::open_meshing::session_world(&app.session);
    let mut starting = None;
    let mut transitions = Vec::new();
    let mut names = BTreeSet::new();
    for b in &world.bodies {
        if b.body.is_mesh() || (b.name != body && !app.session.body_visible(&b.name)) {
            continue;
        }
        let Some(occurrence) = model_id("model/body/", &b.name) else { continue };
        for (face_index, name) in solidcraft_engine::doc::naming::face_names(b).iter().enumerate() {
            if crate::dialogs::planar_face(&app.session, &b.name, face_index).is_none() {
                continue;
            }
            let Some(face) = model_id("model/face/", name) else { continue };
            let support = Support {
                body: b.name.clone(),
                label: name.clone(),
                face: Face { support: surface::Support { occurrence: occurrence.clone(), face }, body: b.body.clone(), index: face_index },
            };
            if b.name == body && face_index == index {
                starting = Some(support);
            } else if transitions.len() < 255 && names.insert((support.face.support.occurrence.clone(), support.face.support.face.clone())) {
                transitions.push(support);
            }
        }
    }
    let starting = starting?;
    transitions.retain(|s| s.face.support != starting.face.support);
    let mut result = vec![starting];
    result.extend(transitions);
    Some(result)
}

#[derive(Clone, PartialEq)]
struct Draft {
    position: Sel,
    height: String,
    along: Option<Value>,
    direction: Option<Value>,
}

impl Draft {
    fn read(d: &Dialog) -> Option<Self> {
        let Kind::Plastic(Pl::Rest { height, .. }) = &d.kind else { return None };
        let position = d.inputs.first()?.items.first()?.clone();
        Some(Self { position, height: height.clone(), along: d.extra.get("along").cloned(), direction: d.extra.get("direction").cloned() })
    }

    fn write(&self, d: &mut Dialog) {
        let (Kind::Plastic(Pl::Rest { height, .. }), Some(position)) = (&mut d.kind, d.inputs.first_mut()) else { return };
        position.items = vec![self.position.clone()];
        *height = self.height.clone();
        for (key, value) in [("along", &self.along), ("direction", &self.direction)] {
            if let Some(value) = value {
                d.extra.insert(key.into(), value.clone());
            } else {
                d.extra.remove(key);
            }
        }
        d.error = None;
    }
}

struct Description {
    instance: InstanceEpoch,
    canvas: Node,
    surface: surface::Motion,
    scene: Arc<Scene>,
    bodies: Vec<String>,
    normal: Vec3,
    point: Vec3,
    along: Vec3,
    round: bool,
}

impl Description {
    fn new(app: &SolveApp, d: &Dialog, draft: &Draft, revision: u64) -> Option<Self> {
        let Kind::Plastic(Pl::Rest { round, .. }) = d.kind else { return None };
        let Sel::Face { body, index, point } = &draft.position else { return None };
        let (_, normal) = crate::dialogs::planar_face(&app.session, body, *index)?;
        let supports = supports(app, body, *index)?;
        let support = supports.first()?.face.support.clone();
        let height = crate::length_input::eval(&app.session.doc, &draft.height, ValueKind::Length).ok().filter(|n| *n >= MIN_HEIGHT && n.is_finite());
        let heading = (!round).then(|| angle(d, normal));
        let instance = InstanceEpoch { module: MODULE.into(), instance: d.opened };
        let recipe = surface::Recipe {
            version: surface::VERSION,
            revision: surface::Revision { instance: instance.clone(), draft: revision, model: app.session.revision },
            support: support.clone(),
            attachment: None,
            turn: heading.map(|_| surface::Turn::Orientation),
            span: height.map(|_| surface::Span { min_mm: MIN_HEIGHT, max_mm: f64::MAX }),
        };
        let binding = surface::Binding {
            support: NodeId::new("rest/support").ok()?,
            coordinates: [NodeId::new("rest/x").ok()?, NodeId::new("rest/y").ok()?, NodeId::new("rest/z").ok()?],
            accept: NodeId::new("rest/accept_position").ok()?,
            cancel: NodeId::new("rest/cancel_position").ok()?,
        };
        let options = supports
            .iter()
            .enumerate()
            .map(|(index, support)| ChoiceOption {
                id: index.to_string(),
                label: Text::User(support.label.clone()),
                icon: None,
                availability: Availability::Enabled,
            })
            .collect();
        let surface = surface::Motion { binding, recipe, transitions: supports.iter().skip(1).map(|s| s.face.support.clone()).collect() };
        let mut fields = vec![value(
            "rest/support",
            "Position",
            ValueType::Choice { options, cardinality: Cardinality::One },
            ValueData::Choice(vec!["0".into()]),
            revision,
        )?];
        let mut bindings = Vec::new();
        for ((id, label), coordinate) in surface.binding.coordinates.iter().zip(["X", "Y", "Z"]).zip(<[f64; 3]>::from(*point)) {
            fields.push(value(id.as_str(), label, ValueType::Length, ValueData::Length(coordinate), revision)?);
            bindings.push(Binding::length(id.clone()));
        }
        for (id, (label, action)) in
            surface.binding.actions(revision).ok()?.into_iter().zip([("OK", UiAction::ApplyPreset), ("Cancel", UiAction::Dismiss)])
        {
            fields.push(Node {
                id,
                kind: NodeKind::Action(Action {
                    label: Text::User(label.into()),
                    icon: None,
                    action: ActionRef::Ui(action),
                    availability: Availability::Enabled,
                    checked: None,
                    pressed: false,
                    busy: false,
                    help: None,
                    shortcut: None,
                }),
                hints: Hints::default(),
            });
        }
        let datum = Datum { reference: support.face.clone(), frame: Frame::Support(support.face), origin_mm: (*point).into() };
        let mut operations =
            vec![Operation { id: NodeId::new(POSITION).ok()?, datum: datum.clone(), motion: Motion::Surface(Box::new(surface.clone())) }];
        if let Some(heading) = heading {
            let field = NodeId::new("rest/along").ok()?;
            fields.push(value(field.as_str(), "Angle", ValueType::Angle, ValueData::Angle(heading), revision)?);
            bindings.push(Binding::angle(field.clone()));
            operations.push(Operation {
                id: NodeId::new(ROTATE).ok()?,
                datum: datum.clone(),
                motion: Motion::Turn { angle: field, axis: normal.into(), domain: TurnDomain::Orientation },
            });
        }
        if let Some(height) = height {
            let field = NodeId::new("rest/height_mm").ok()?;
            fields.push(value(field.as_str(), "Height", ValueType::Length, ValueData::Length(height), revision)?);
            let mut height_binding = Binding::length(field.clone());
            height_binding.min = Some(MIN_HEIGHT);
            bindings.push(height_binding);
            operations.push(Operation { id: NodeId::new(HEIGHT).ok()?, datum, motion: Motion::Span { length: field, direction: normal.into() } });
        }
        let fallback = node("rest/fields", NodeKind::Group { purpose: GroupPurpose::Section, label: None, children: fields })?;
        let canvas = node("rest/canvas", ManipulationSet::new(bindings, operations).canvas(fallback).ok()?)?;
        let bodies = supports.iter().map(|s| s.body.clone()).collect();
        let scene = Arc::new(Scene {
            revision: surface.recipe.revision.clone(),
            faces: supports.into_iter().map(|s| Some(s.face)).collect(),
            attachment: None,
            heading: heading.map(surface::Heading::Radians),
            span_mm: height,
        });
        Some(Self { instance, canvas, scene, surface, bodies, normal, point: *point, along: dir_at(normal, heading.unwrap_or(0.0)), round })
    }

    fn field(&self, path: &str) -> Option<&Node> {
        let NodeKind::Canvas { fallback, .. } = &self.canvas.kind else { return None };
        fallback.children().find(|field| field.id.as_str() == path)
    }

    fn key(&self, operation: &str) -> Option<Key> {
        Some(Key { instance: self.instance.clone(), canvas: self.canvas.id.clone(), operation: NodeId::new(operation).ok()? })
    }

    fn reduce(&self, app: &SolveApp, draft: &mut Draft, writes: &[(NodeId, ValueData)], drag: Option<(bool, f64)>) -> Result<(), String> {
        match writes {
            [(field, ValueData::Length(height))] if field.as_str() == "rest/height_mm" => {
                draft.height = if let Some((false, step)) = drag {
                    let snapped = Snap::Step(step).apply(0.0, *height, None).ok_or("invalid Rest height step")?;
                    if snapped <= MIN_HEIGHT {
                        crate::canvas::format_len(&app.session.doc, MIN_HEIGHT)
                    } else {
                        crate::canvas::format_len_drag(&app.session.doc, snapped, step, app.preferences.length_decimals)
                    }
                } else {
                    crate::canvas::format_len(&app.session.doc, *height)
                };
            }
            [(field, ValueData::Angle(radians))] if field.as_str() == "rest/along" && !self.round => {
                let angle = drag.map_or(*radians, |(free, _)| pulled(radians.to_degrees(), self.normal, STEP_DEG, free).to_radians());
                draft.along = Some(pt(dir_at(self.normal, angle)));
            }
            [(_, ValueData::Choice(support)), (_, ValueData::Length(x)), (_, ValueData::Length(y)), (_, ValueData::Length(z))] => {
                let [support] = support.as_slice() else { return Err("invalid Rest support".into()) };
                let support = support.parse::<u16>().map_err(|_| "invalid Rest support")?;
                let candidate = surface::Location { support, point_mm: [*x, *y, *z] };
                let tangent = (!self.round).then_some((self.point.into(), self.along.into()));
                let (placed, along) = self.scene.placement(&self.surface, candidate, tangent).map_err(|e| e.to_string())?;
                let offset = usize::from(support);
                let body = self.bodies.get(offset).ok_or("missing Rest body")?.clone();
                let index = self.scene.faces.get(offset).and_then(Option::as_ref).ok_or("missing Rest face")?.index;
                draft.position = Sel::Face { body, index, point: placed.point_mm.into() };
                if draft.direction.is_some() {
                    draft.direction = Some(pt(placed.normal.into()));
                }
                if (!self.round && support != 0) || draft.along.is_some() {
                    draft.along = along.map(|along| pt(along.into()));
                }
            }
            _ => return Err("invalid Rest edit".into()),
        }
        Ok(())
    }
}

pub(crate) struct State {
    view: Id,
    design: u64,
    session: u64,
    description: Description,
    index: Index,
    router: Router,
    queue: IntentQueue,
    edit: EditSession<Draft>,
    last: Draft,
    turn_editor: Option<Editor>,
    overlay: Overlay,
}

impl State {
    fn new(app: &SolveApp, proj: &Proj, view: Id, design: u64, revision: u64) -> Option<Self> {
        let d = app.dialog.as_ref()?;
        let last = Draft::read(d)?;
        let description = Description::new(app, d, &last, revision)?;
        let index = Self::index(&description, proj, view)?;
        let edit = EditSession::new(description.instance.clone(), &description.canvas, last.clone()).ok()?;
        Some(Self {
            view,
            design,
            session: app.session.uid,
            description,
            index,
            router: Router::new(view, design),
            queue: IntentQueue::new(),
            edit,
            last,
            turn_editor: None,
            overlay: Overlay::default(),
        })
    }

    fn index(description: &Description, proj: &Proj, view: Id) -> Option<Index> {
        let mut index = Index::new(view, *proj);
        index.add(&description.instance, &description.canvas).ok()?;
        index.surface(&description.key(POSITION)?, Arc::clone(&description.scene)).ok()?;
        if !description.round {
            let _ = index.turn_zero(&description.key(ROTATE)?, axes(description.normal).0.into());
        }
        let span = description.key(HEIGHT)?;
        if index.motion(&span).is_some() {
            let _ = index.span(&span, SpanMap::new(1.0, 0.0)?, |_, _, _| false, None, |_| None);
        }
        Some(index)
    }

    fn same_opening(&self, app: &SolveApp) -> bool {
        self.session == app.session.uid
            && self.description.scene.revision.model == app.session.revision
            && app.dialog.as_ref().is_some_and(|d| {
                d.opened == self.description.instance.instance
                    && enabled(app, d)
                    && matches!(d.kind, Kind::Plastic(Pl::Rest { round, .. }) if round == self.description.round)
            })
    }

    fn active(&self) -> bool {
        self.router.drag().is_some() || self.router.pending_key().is_some()
    }

    fn dispatch(&mut self, app: &SolveApp, host: HostInstance, intent: Intent, free: bool, step: f64) -> Result<(), String> {
        let binding = &self.description.surface.binding;
        let operation = self.description.key(POSITION).ok_or("missing Rest position")?.operation;
        let actions = binding.actions(self.edit.attempt_revision()).map_err(|e| e.to_string())?;
        let exact_surface = actions.contains(&intent.node) || binding.coordinates.contains(&intent.node) || binding.support == intent.node;
        let exact = matches!(intent.act, Act::SetAt { .. });
        let reduce =
            |draft: &mut Draft, values: &[(NodeId, ValueData)]| self.description.reduce(app, draft, values, (!exact).then_some((free, step)));
        let outcome = if exact_surface {
            let current = surface::Location { support: 0, point_mm: self.description.point.into() };
            self.edit.handle_surface(host, intent, &operation, current, reduce)
        } else {
            self.edit.handle(host, intent, reduce)
        };
        outcome.map(|_| ()).map_err(|e| format!("{e:?}"))
    }

    fn publish(&mut self, app: &mut SolveApp) {
        if self.last != *self.edit.draft() {
            self.last = self.edit.draft().clone();
            if let Some(d) = app.dialog.as_mut() {
                self.last.write(d);
            }
        }
    }

    fn discard(&mut self, app: &mut SolveApp) {
        let _ = self.router.cancel();
        if self.same_opening(app) && app.dialog.as_ref().and_then(Draft::read).as_ref() == Some(&self.last) {
            self.edit.disconnect(HostInstance::default());
            self.publish(app);
        }
    }
}

pub(crate) fn can_apply(app: &SolveApp, d: &Dialog) -> bool {
    app.viewport.rest_handles.as_ref().is_none_or(|state| state.description.instance.instance != d.opened || state.edit.can_apply())
}

pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    let Some(mut state) = app.viewport.rest_handles.take() else { return false };
    let active = state.active() || state.router.has_next_press() || state.turn_editor.is_some();
    state.discard(app);
    active
}

pub(crate) fn hit(app: &SolveApp, view: Id, point: Pos2, precision: PointerPrecision) -> bool {
    app.viewport.rest_handles.as_ref().is_some_and(|s| {
        s.view == view && s.same_opening(app) && !s.index.hits(Press { view, point, precision, owner: Owner::Primary }, |_| true).is_empty()
    })
}

pub(crate) fn obstacles(app: &SolveApp, d: &Dialog) -> Vec<Rect> {
    app.viewport
        .rest_handles
        .as_ref()
        .filter(|s| s.description.instance.instance == d.opened && enabled(app, d))
        .into_iter()
        .flat_map(|s| s.index.marks())
        .filter_map(|(_, mark)| mark.grip().map(super::hit_area))
        .collect()
}

pub(crate) fn route(app: &mut SolveApp, ui: &Ui, response: &Response, proj: &Proj, camera: Navigation, _: bool) -> bool {
    let design = app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id);
    if design != crate::view_windows::focused_view(app) || app.viewport.card || !crate::view_windows::shows_tool(app) {
        if app.viewport.rest_handles.as_ref().is_some_and(|s| s.design == design) {
            cancel(app);
        }
        return false;
    }
    let previous = app.viewport.rest_handles.take();
    if app.applying.is_some() || app.dialog.as_ref().is_none_or(|d| !enabled(app, d)) {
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
                || app.dialog.as_ref().and_then(Draft::read).as_ref() != Some(&state.last) =>
        {
            state.discard(app);
            return false;
        }
        Some(state) if state.active() || state.router.has_next_press() => state,
        Some(mut state) => {
            let Some(index) = State::index(&state.description, proj, response.id) else { return false };
            state.index = index;
            state
        }
        None => {
            let Some(state) = State::new(app, proj, response.id, design, 0) else { return false };
            state
        }
    };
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
            let marks = list
                .marks
                .into_iter()
                .map(|key| {
                    let name = match key.operation.as_str() {
                        POSITION => "Position",
                        ROTATE => "Angle",
                        _ => "Height",
                    };
                    (key, solidcraft_ui_text::tr_label(name).to_owned())
                })
                .collect();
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
            state.turn_editor = None;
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
        && state.turn_editor.is_none()
        && let Some(settled) = State::new(app, proj, response.id, design, state.edit.revision())
    {
        state = settled;
    }
    app.viewport.rest_handles = Some(state);
    used
}

fn focus(app: &mut SolveApp, state: &mut State, key: &Key) {
    match key.operation.as_str() {
        HEIGHT => {
            if let Some(d) = app.dialog.as_mut() {
                d.focus = true;
            }
        }
        ROTATE => {
            state.turn_editor = state.description.field("rest/along").and_then(|field| Editor::open(&state.description.instance, field));
        }
        _ => {}
    }
}

fn available(app: &SolveApp, press: Press, revision: u64, key: &Key) -> bool {
    app.viewport
        .rest_handles
        .as_ref()
        .is_some_and(|s| s.same_opening(app) && !s.active() && s.edit.revision() == revision && s.index.hits(press, |_| true).contains(&key))
}

fn activate(app: &mut SolveApp, ctx: &egui::Context, press: Press, revision: u64, key: &Key) {
    if available(app, press, revision, key)
        && let Some(mut state) = app.viewport.rest_handles.take()
    {
        focus(app, &mut state, key);
        app.viewport.rest_handles = Some(state);
        ctx.request_repaint();
    }
}

pub(crate) fn paint(app: &mut SolveApp, ui: &mut Ui, painter: &Painter, proj: &Proj, view: Id) {
    if !app.viewport.rest_handles.as_ref().is_some_and(|state| state.view == view && state.same_opening(app)) {
        return;
    }
    let Some(mut state) = app.viewport.rest_handles.take() else { return };
    let drag = state.router.drag();
    let hovered = ui.input(|i| i.pointer.hover_pos()).and_then(|point| {
        state.index.hits(Press { view: state.view, point, precision: PointerPrecision::Fine, owner: Owner::Primary }, |_| true).into_iter().next()
    });
    if drag.is_some()
        && let Some(d) = &app.dialog
        && let Sel::Face { body, index, point } = &state.last.position
        && let Some((_, normal)) = crate::dialogs::planar_face(&app.session, body, *index)
        && let Some(points) = footprint(app, d, *point, normal).into_iter().map(|p| proj.to_screen(p)).collect::<Option<Vec<_>>>()
        && points.len() >= 3
    {
        super::look::footprint(painter, &points, &solidcraft_theme::Tokens::get());
    }
    state.index.paint(painter, crate::select_other::hovered_handle(app).or(hovered), drag);
    for (key, mark) in state.index.marks() {
        let (name, mark) = (
            match key.operation.as_str() {
                POSITION => "rest:position",
                ROTATE => "rest:rotate",
                _ => "rest:height",
            },
            drag.filter(|d| d.active_key() == Some(key)).map_or(mark, |d| d.mark()),
        );
        if let Some(grip) = mark.grip() {
            crate::scenario::publish_handle(name, grip);
        }
    }
    if crate::canvas::boxes_shown(ui.ctx())
        && let Some((_, mark)) = state.index.marks().find(|(key, _)| key.operation.as_str() == ROTATE)
        && let Some(anchor) = mark.grip()
        && let Some(field) = state.description.field("rest/along")
        && let NodeKind::Value(value) = &field.kind
        && let ValueData::Angle(radians) = value.value
        && (state.turn_editor.is_some() || hovered.is_some_and(|key| key.operation.as_str() == ROTATE))
    {
        let text = format!("{:.1}°", radians.to_degrees());
        let label = Label { field, pivot: mark.pivot(), anchor, text: &text };
        let response =
            state.overlay.show(ui, &state.description.instance, Some((anchor, PointerPrecision::Fine)), &[label], state.turn_editor.as_mut());
        if let Some(editor) = state.turn_editor.as_ref() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                state.turn_editor = None;
                app.esc_handled = true;
            } else if response.editor.is_some_and(|r| r.lost_focus()) {
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                if enter
                    && let Some(intent) = editor.intent(ui.ctx(), Phase::Commit)
                    && state.dispatch(app, HostInstance::default(), intent, true, 1.0).is_ok()
                {
                    state.publish(app);
                    state.turn_editor = None;
                    if let Some(settled) = State::new(app, proj, view, state.design, state.edit.revision()) {
                        state = settled;
                    }
                } else {
                    state.turn_editor = None;
                }
            }
        } else if response.values.iter().any(|(_, response)| response.clicked()) {
            state.turn_editor = Editor::open(&state.description.instance, field);
        }
    }
    app.viewport.rest_handles = Some(state);
}

#[cfg(test)]
#[path = "rest_tests.rs"]
mod tests;
