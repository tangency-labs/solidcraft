//! Bridge a selected feature and its finished sketch to the shared editor.
//! The document owns values. Only activation and transient label placement survive between frames.
use super::SolveApp;
use solidcraft_engine::{
    Sel,
    doc::{ParamRow, expr::Kind},
};
use solidcraft_ui_intent::{
    Availability, CommitPolicy, Hints, InstanceEpoch, Node, NodeId, NodeKind, Text, ValueData, ValueNode, ValueType,
    manipulation::{
        Authority, Binding,
        selection::{Access, DimensionId, Emphasis, Measurement, Selection, Witness},
    },
};
use solidcraft_ui_kit::manipulations::Editor;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct State {
    selection: Selection,
    chosen_revision: Option<u64>,
    labels: BTreeMap<(u64, DimensionId), Placement>,
    grab: Option<Grab>,
    // Cancelled label presses remain unavailable to box selection until up.
    consumed: bool,
    scope: Option<(String, Option<u64>, Option<u64>)>,
}

#[derive(Clone, Copy, Default)]
struct Placement {
    offset: egui::Vec2,
    point: Option<cad_values::Vec2>,
}

struct Grab {
    key: (u64, DimensionId),
    widget: egui::Id,
    proj: crate::viewport::Proj,
    selection: Vec<Sel>,
    all_bodies: bool,
    revision: u64,
    press: egui::Pos2,
    original: Placement,
    preview: Placement,
    plane: Option<(cad_values::Plane, egui::Vec2)>,
}

impl Grab {
    fn current(&self, app: &SolveApp) -> bool {
        let v = &app.viewport;
        self.key.0 == crate::view_windows::focused_view(app)
            && v.pending_tile_focus.is_none_or(|id| id == self.key.0)
            && self.selection == app.session.selection
            && self.all_bodies == app.session.selection_all_bodies
            && self.revision == app.session.model_revision()
            && v.dimension_selection
                .scope
                .as_ref()
                .is_some_and(|(doc, feature, sketch)| *doc == app.session.document_id && *feature == v.edit_feature && *sketch == v.edit_dimensions)
    }
}

fn view(app: &SolveApp) -> u64 {
    app.viewport.compass_view.unwrap_or_else(|| app.docs.views.active().id)
}

pub(crate) fn prepare(app: &mut SolveApp) {
    if app.viewport.dimension_selection.grab.as_ref().is_some_and(|grab| !grab.current(app)) {
        app.viewport.dimension_selection.cancel_label();
    }
    let v = &mut app.viewport;
    let state = &mut v.dimension_selection;
    if state.chosen_revision.is_some_and(|revision| revision != app.session.model_revision()) {
        state.selection.clear();
        state.chosen_revision = None;
    }
    if v.edit_feature.is_none() && v.edit_dimensions.is_none() {
        if state.scope.is_some() {
            state.reset_scope();
        }
        return;
    }
    let suspended = app.tool.is_some() || app.dialog.is_some() || app.session.active_sketch.is_some() || app.applying.is_some();
    if !state
        .scope
        .as_ref()
        .is_some_and(|(doc, feature, sketch)| *doc == app.session.document_id && *feature == v.edit_feature && *sketch == v.edit_dimensions)
    {
        state.reset_scope();
        if !suspended {
            state.scope = Some((app.session.document_id.clone(), v.edit_feature, v.edit_dimensions));
        }
    } else if suspended {
        state.cancel_label();
    }
}

fn identity(owner: &str, id: u64, local: &str) -> Option<DimensionId> {
    Some(DimensionId { owner: NodeId::new(format!("{owner}/{id}")).ok()?, local: key(local)? })
}

// Preserve case and punctuation. Never collapse two names to the same slug.
fn key(name: &str) -> Option<NodeId> {
    if name.len() > solidcraft_ui_intent::MAX_ID_BYTES / 2 {
        return None;
    }
    use std::fmt::Write;
    let mut encoded = String::new();
    for b in name.bytes() {
        write!(encoded, "{b:02x}").ok()?;
    }
    NodeId::new(encoded).ok()
}

fn field(name: &str) -> Option<NodeId> {
    NodeId::new(format!("selection/{}", key(name)?)).ok()
}

pub(crate) fn emphasis(app: &SolveApp, feature: bool, owner: u64, name: &str) -> Emphasis {
    let selection = &app.viewport.dimension_selection.selection;
    if selection.chosen().is_none() || app.viewport.dimension_selection.chosen_revision != Some(app.session.model_revision()) {
        return Emphasis::Passive;
    }
    identity(if feature { "feature" } else { "sketch" }, owner, name).map_or(Emphasis::Passive, |id| selection.visible_emphasis(&id))
}

fn witnesses(app: &SolveApp, feature: u64) -> BTreeSet<Witness> {
    use solidcraft_engine::doc::naming;
    let mut out = BTreeSet::new();
    let world = crate::open_meshing::still_world(app);
    for pick in &app.session.selection {
        let witness = match pick {
            Sel::Face { body, index, .. } => world
                .body(body)
                .filter(|b| crate::context_menu::face_feature(app, b, *index) == Some(feature))
                .and_then(|b| naming::face_names(b).get(*index).and_then(|n| key(n)))
                .map(Witness::Face),
            Sel::Edge { body, index, .. } => world
                .body(body)
                .filter(|b| super::edge_feature(app, b, *index) == Some(feature))
                .and_then(|b| naming::edge_names(b).get(*index).and_then(|n| key(n)))
                .map(Witness::Edge),
            _ => None,
        };
        out.extend(witness);
    }
    if out.is_empty()
        && let Ok(id) = NodeId::new(format!("feature/{feature}"))
    {
        out.insert(Witness::Feature(id));
    }
    out
}

pub(crate) fn place(view: egui::Rect, rect: egui::Rect, offset: egui::Vec2) -> egui::Rect {
    let room = view.shrink2(rect.size() * 0.5);
    if room.is_positive() { egui::Rect::from_center_size(room.clamp(rect.center() + offset), rect.size()) } else { rect }
}

fn placement(app: &SolveApp, feature: bool, owner: u64, local: &str) -> Option<Placement> {
    let state = &app.viewport.dimension_selection;
    if state.labels.is_empty() && state.grab.is_none() {
        return None;
    }
    let key = (view(app), identity(if feature { "feature" } else { "sketch" }, owner, local)?);
    if let Some(grab) = &state.grab
        && grab.key == key
    {
        return Some(grab.preview);
    }
    state.labels.get(&key).copied()
}

pub(crate) fn offset(app: &SolveApp, feature: bool, owner: u64, local: &str) -> egui::Vec2 {
    placement(app, feature, owner, local).unwrap_or_default().offset
}

pub(crate) fn plane_point(app: &SolveApp, owner: u64, local: &str) -> Option<cad_values::Vec2> {
    placement(app, false, owner, local)?.point
}

/// Only transient labels come here. Published annotations keep their
/// owning-plane drag and sketch.dimension_text command.
pub(crate) fn start_label(app: &mut SolveApp, resp: &egui::Response, proj: &crate::viewport::Proj, press: egui::Pos2) -> bool {
    if app.viewport.dimension_selection.grab.is_some() || !proj.rect.contains(press) || view(app) != crate::view_windows::focused_view(app) {
        return false;
    }
    let mut plane = None;
    let target = if let Some((s, arrow)) = super::hit(press) {
        let Some(id) = super::target(app) else { return false };
        if arrow || !s.snapshot.current(app, id) {
            return false;
        }
        identity("feature", id, &s.input.name)
    } else {
        crate::dim_view::model_hit(press).filter(|m| m.on_plane.is_none() && Some(m.sketch) == app.viewport.edit_dimensions).and_then(|m| {
            if !app.viewport.screen_dimensions {
                let st = crate::open_meshing::still_world(app);
                plane = Some((st.sketch(m.sketch)?.plane, m.text.center() - press));
            }
            identity("sketch", m.sketch, &m.id)
        })
    };
    let Some(id) = target else { return false };
    let key = (view(app), id);
    let state = &mut app.viewport.dimension_selection;
    let original = state.labels.get(&key).copied().unwrap_or_default();
    state.consumed = false;
    state.grab = Some(Grab {
        key,
        widget: resp.id,
        proj: *proj,
        selection: app.session.selection.clone(),
        all_bodies: app.session.selection_all_bodies,
        revision: app.session.model_revision(),
        press,
        original,
        preview: original,
        plane,
    });
    true
}

impl State {
    fn reset_scope(&mut self) {
        // A scope owns placements, but the original press still belongs to
        // the cancelled label until primary goes up or a new press begins.
        *self = Self { consumed: self.consumed || self.grab.is_some(), ..Self::default() };
    }

    pub(crate) fn cancel_label(&mut self) -> bool {
        let cancelled = self.grab.take().is_some();
        self.consumed |= cancelled;
        cancelled
    }
}

/// Keep the captured placement immutable until the owning viewport receives
/// an actual primary release. Other tiles share the state but never sample it.
pub(crate) fn move_label(app: &mut SolveApp, ui: &egui::Ui, resp: &egui::Response, proj: &crate::viewport::Proj, interrupted: bool) -> bool {
    let blocked = crate::ui_kit::input_blocked();
    let Some(active) = &app.viewport.dimension_selection.grab else {
        let consumed = &mut app.viewport.dimension_selection.consumed;
        if !*consumed || blocked {
            return *consumed;
        }
        let (pressed, down) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down()));
        *consumed = down && !pressed;
        return !pressed;
    };
    if active.key.0 != view(app) {
        return true;
    }
    // The compact embed does not run toolbar shortcuts.
    let escape = !blocked && ui.input(|i| i.key_pressed(egui::Key::Escape));
    if escape {
        app.esc_handled = true;
    }
    let cancelled = interrupted
        || escape
        || !active.current(app)
        || app.session.active_sketch.is_some()
        || app.tool.is_some()
        || app.dialog.is_some()
        || app.applying.is_some()
        || app.viewport.touch.owned()
        || app.viewport.context_menu.is_some()
        || crate::select_other::is_open(app)
        || app.pointers.frame().events.iter().any(|e| e.phase == crate::input_sources::Phase::Cancel);
    let cancelled = cancelled || active.widget != resp.id || active.proj.rect != proj.rect || active.proj.vp != proj.vp;
    let state = &mut app.viewport.dimension_selection;
    if cancelled {
        state.cancel_label();
        return true;
    }
    if blocked {
        return true;
    }
    let Some(mut grab) = state.grab.take() else { return false };
    let primary = egui::PointerButton::Primary;
    let released = resp.drag_stopped_by(primary);
    // Any invalid position or failed plane projection below cancels the
    // placement, without lending the same press to another interaction.
    state.consumed = !released && ui.input(|i| i.pointer.primary_down());
    // Response::dragged_by reads the same egui input lock.
    let dragging = resp.dragged_by(primary);
    let started = resp.drag_started_by(primary);
    let pos = ui.input(|input| {
        // Only the owning press matters: ignore earlier hover samples
        // and stop at its up event, including a release followed by motion.
        let press = |event: &egui::Event| matches!(event, egui::Event::PointerButton { button, pressed:true, .. } if *button == primary);
        let start = if started { input.events.iter().rposition(press).map_or(0, |i| i + 1) } else { 0 };
        for event in &input.events[start..] {
            match event {
                egui::Event::PointerMoved(p) if !proj.rect.contains(*p) => return None,
                egui::Event::PointerGone => return None,
                egui::Event::PointerButton { pos, button, pressed, .. } if *button == primary => {
                    return (released && !*pressed).then_some(*pos);
                }
                _ => {}
            }
        }
        if dragging && !released { input.pointer.interact_pos() } else { None }
    });
    let Some(p) = pos.filter(|p| proj.rect.contains(*p)) else { return true };
    if let Some((plane, delta)) = grab.plane {
        let Some(point) = crate::dim_view::on_plane(&grab.proj, &plane, p + delta).filter(|p| p.is_finite()) else { return true };
        grab.preview = Placement { offset: egui::Vec2::ZERO, point: Some(point) };
    } else {
        grab.preview.offset = grab.original.offset + (p - grab.press);
        if !grab.preview.offset.is_finite() {
            return true;
        }
    }
    state.consumed = false;
    if released {
        state.labels.insert(grab.key, grab.preview);
    } else {
        state.grab = Some(grab);
    }
    true
}

pub(crate) enum Route {
    Sketch,
    Edit(Box<Editor>),
    Revealed,
    Unavailable,
    ReadOnly,
}

/// Collect on explicit activation only. Pointer motion never rebuilds
/// parameter rows, opens an editor or acquires a selection.
pub(crate) fn activate(app: &mut SolveApp, feature: bool, owner: u64, local: &str) -> Option<Route> {
    let chosen = identity(if feature { "feature" } else { "sketch" }, owner, local)?;
    let doc = &app.session.doc;
    let live = app.session.model.state().driven_params();
    let rows = doc.param_completion_rows_with(Some(&live));
    let rows: BTreeMap<_, _> = rows.iter().map(|row| (row.name.as_str(), row)).collect();
    let mut reports = Vec::new();
    if let Some(id) = super::target(app) {
        let sources = witnesses(app, id);
        for input in super::feature_inputs(app, id, rows.values().copied()) {
            if !matches!(input.kind, Kind::Angle | Kind::Length) {
                continue;
            }
            let Some(mid) = identity("feature", id, &input.name) else { continue };
            let m = Measurement { id: mid, field: field(&input.name), published: false };
            reports.extend(sources.iter().cloned().map(|source| (source, m.clone())));
        }
    }
    let sketch = if feature { app.viewport.edit_dimensions } else { Some(owner) };
    if let Some(id) = sketch
        && let Ok(sk) = doc.sketch(id)
    {
        for c in &sk.constraints {
            let Some(mid) = identity("sketch", id, &c.id) else { continue };
            if c.param.is_none() && !c.driven {
                continue;
            }
            let parameter = c.param.as_deref().filter(|name| !c.driven && rows.get(name).is_some_and(|r| r.value.is_some())).and_then(field);
            let source = Witness::Sketch(mid.owner.clone());
            reports.push((source, Measurement { id: mid, field: parameter, published: false }));
        }
    }
    let epoch = InstanceEpoch { module: "selection".into(), instance: app.session.model_revision() };
    let mut nodes = Vec::new();
    let mut bindings = Vec::new();
    let mut pending: BTreeSet<_> = reports.iter().filter_map(|(_, m)| m.field.clone()).collect();
    let mut by_field = BTreeMap::new();
    for row in rows.values() {
        if let Some(id) = field(&row.name) {
            by_field.insert(id, *row);
        }
    }
    let local_fields = pending.clone();
    let mut external = BTreeMap::new();
    let mut visited = BTreeSet::new();
    while let Some(id) = pending.pop_first() {
        if !visited.insert(id.clone()) {
            continue;
        }
        let row = by_field.get(&id)?;
        let (binding, node) = parameter(row, id, &rows, epoch.instance)?;
        if let Authority::Linked { driver } = &binding.authority {
            pending.insert(driver.clone());
        }
        // The link chain can leave the selected feature and sketch. Add
        // just its final editable owner, identified by parameter name.
        if binding.authority == Authority::Input
            && !local_fields.contains(&node.id)
            && let Some((id, scope)) = driver_owner(app, row)
        {
            let witness = if scope.0.is_some() { Witness::Feature(id.owner.clone()) } else { Witness::Sketch(id.owner.clone()) };
            external.insert(id.clone(), scope);
            reports.push((witness, Measurement { id, field: Some(node.id.clone()), published: false }));
        }
        nodes.push(node);
        bindings.push(binding);
    }
    let state = &mut app.viewport.dimension_selection;
    state.scope = Some((app.session.document_id.clone(), app.viewport.edit_feature, app.viewport.edit_dimensions));
    let mut dims = state.selection.collect(&epoch, &bindings, &nodes, &[], reports).ok()?;
    if !dims.activate(&chosen) {
        return None;
    }
    state.chosen_revision = Some(epoch.instance);
    let linked = feature
        .then(|| {
            dims.marks()
                .find(|mark| {
                    mark.measurement.id == chosen && mark.binding().is_some_and(|binding| matches!(binding.authority, Authority::Linked { .. }))
                })
                .and_then(|mark| mark.field())
                .cloned()
        })
        .flatten();
    if let Some(mut authored) = linked {
        // A link controls the evaluated value, but its expression is still
        // authored on this feature. Open that field's expression editor.
        let NodeKind::Value(value) = &mut authored.kind else { return None };
        value.availability = Availability::Enabled;
        if let Some(Access::Reveal(driver)) = dims.access() {
            let visible = dims
                .marks()
                .find(|mark| mark.field().is_some_and(|node| node.id == driver.id) && !external.contains_key(&mark.measurement.id))
                .map(|mark| mark.measurement.id.clone());
            if let Some(id) = visible {
                dims.activate(&id);
            }
        }
        return Editor::open(&epoch, &authored).map(Box::new).map(Route::Edit);
    }
    match dims.access()? {
        Access::ReadOnly => Some(Route::ReadOnly),
        Access::Edit(_) if !feature => Some(Route::Sketch),
        Access::Edit(node) => Editor::open(&epoch, node).map(Box::new).map(Route::Edit),
        Access::Reveal(driver) => {
            let mark = dims.marks().find(|m| m.field().is_some_and(|node| node.id == driver.id)).map(|m| m.measurement.id.clone());
            let row = by_field.get(&driver.id)?;
            let Some(id) = mark else {
                app.set_status(tr!("ui.dimension_driver_unavailable", name = &row.name), false);
                return Some(Route::Unavailable);
            };
            dims.activate(&id);
            if let Some(&(feature, sketch)) = external.get(&id) {
                // Change only the displayed dimensions. Keep the driver
                // chosen through the next frame's scope reconciliation.
                state.cancel_label();
                app.viewport.edit_feature = feature;
                app.viewport.edit_dimensions = sketch;
                state.scope = Some((app.session.document_id.clone(), feature, sketch));
            }
            app.set_status(format!("{} = {}", row.name, row.expression), false);
            Some(Route::Revealed)
        }
    }
}

type DriverScope = (Option<u64>, Option<u64>);

fn driver_owner(app: &SolveApp, row: &ParamRow) -> Option<(DimensionId, DriverScope)> {
    let doc = &app.session.doc;
    let assembly = solidcraft_engine::doc::drawing::template::is_assembly(doc);
    for f in &doc.features {
        if f.suppressed || (assembly && f.component != app.session.active_component) {
            continue;
        }
        match row.source {
            "feature" if !super::feature_inputs(app, f.id, [row]).is_empty() => {
                let scope = crate::context_menu::feature_and_sketch(app, Some(f.id));
                return Some((identity("feature", f.id, &row.name)?, scope));
            }
            "sketch" => {
                if let Ok(sketch) = doc.sketch(f.id)
                    && let Some(c) = sketch.constraints.iter().find(|c| !c.driven && c.param.as_deref() == Some(row.name.as_str()))
                {
                    return Some((identity("sketch", f.id, &c.id)?, (None, Some(f.id))));
                }
            }
            _ => {}
        }
    }
    None
}

fn parameter(row: &ParamRow, id: NodeId, rows: &BTreeMap<&str, &ParamRow>, revision: u64) -> Option<(Binding, Node)> {
    let n = row.value?;
    let kind = Kind::from_unit(&row.unit);
    let (mut binding, ty, value) = match kind {
        Kind::Length => (Binding::length(id.clone()), ValueType::Length, ValueData::Length(n)),
        Kind::Angle => (Binding::angle(id.clone()), ValueType::Angle, ValueData::Angle(n.to_radians())),
        _ => return None,
    };
    // Only a direct alias to another model dimension identifies a driver.
    // User parameter expressions remain authored and editable on the input.
    if row.read_only {
        binding.authority = Authority::Result;
    } else if let Some(driver) = rows.get(row.expression.trim())
        && matches!(driver.source, "feature" | "sketch")
        && Kind::from_unit(&driver.unit) == kind
        && !driver.read_only
    {
        binding.authority = Authority::Linked { driver: field(&driver.name)? };
    }
    let label = Text::User(row.name.clone());
    let availability = if binding.authority == Authority::Input { Availability::Enabled } else { Availability::Disabled(label.clone()) };
    let value = ValueNode { label: Some(label), ty, value, revision, availability, commit: CommitPolicy::OnSubmit, help: None };
    Some((binding, Node { id, kind: NodeKind::Value(value), hints: Hints::default() }))
}
