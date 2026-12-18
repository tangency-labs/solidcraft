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
    offsets: BTreeMap<DimensionId, egui::Vec2>,
    grab: Option<(DimensionId, egui::Pos2, egui::Vec2)>,
    scope: Option<(String, Option<u64>, Option<u64>)>,
}

pub(crate) fn prepare(app: &mut SolveApp) {
    let v = &mut app.viewport;
    let state = &mut v.dimension_selection;
    if app.tool.is_some() || app.dialog.is_some() || app.session.active_sketch.is_some() || (v.edit_feature.is_none() && v.edit_dimensions.is_none())
    {
        if state.scope.is_some() {
            *state = State::default();
        }
        return;
    }
    if !state
        .scope
        .as_ref()
        .is_some_and(|(doc, feature, sketch)| *doc == app.session.document_id && *feature == v.edit_feature && *sketch == v.edit_dimensions)
    {
        *state = State::default();
        state.scope = Some((app.session.document_id.clone(), v.edit_feature, v.edit_dimensions));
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
    if selection.chosen().is_none() {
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

pub(crate) fn offset(app: &SolveApp, feature: bool, owner: u64, local: &str) -> egui::Vec2 {
    let offsets = &app.viewport.dimension_selection.offsets;
    if offsets.is_empty() {
        return egui::Vec2::ZERO;
    }
    identity(if feature { "feature" } else { "sketch" }, owner, local).and_then(|id| offsets.get(&id).copied()).unwrap_or_default()
}

/// Only transient labels come here. Published annotations keep their
/// owning-plane drag and sketch.dimension_text command.
pub(crate) fn start_label(app: &mut SolveApp, press: egui::Pos2) -> bool {
    let target = if let Some((s, arrow)) = super::hit(press) {
        let Some(id) = super::target(app) else { return false };
        if arrow || !s.snapshot.current(app, id) {
            return false;
        }
        identity("feature", id, &s.input.name)
    } else {
        crate::dim_view::model_hit(press)
            .filter(|m| m.on_plane.is_none() && Some(m.sketch) == app.viewport.edit_dimensions)
            .and_then(|m| identity("sketch", m.sketch, &m.id))
    };
    let Some(id) = target else { return false };
    let state = &mut app.viewport.dimension_selection;
    let original = state.offsets.get(&id).copied().unwrap_or_default();
    state.grab = Some((id, press, original));
    true
}

impl State {
    pub(crate) fn moving(&self) -> bool {
        self.grab.is_some()
    }

    pub(crate) fn move_label(&mut self, pos: Option<egui::Pos2>, down: bool) {
        if let Some((id, press, original)) = &self.grab
            && let Some(p) = pos
        {
            let offset = *original + (p - *press);
            if offset.is_finite() {
                self.offsets.insert(id.clone(), offset);
            }
        }
        if !down {
            self.grab = None;
        }
    }
}

pub(crate) enum Route {
    Sketch,
    Edit(Box<Editor>),
    Revealed,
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
        nodes.push(node);
        bindings.push(binding);
    }
    let state = &mut app.viewport.dimension_selection;
    state.scope = Some((app.session.document_id.clone(), app.viewport.edit_feature, app.viewport.edit_dimensions));
    let mut dims = state.selection.collect(&epoch, &bindings, &nodes, &[], reports).ok()?;
    if !dims.activate(&chosen) {
        return None;
    }
    match dims.access()? {
        Access::ReadOnly => Some(Route::ReadOnly),
        Access::Edit(_) if !feature => Some(Route::Sketch),
        Access::Edit(node) => Editor::open(&epoch, node).map(Box::new).map(Route::Edit),
        Access::Reveal(driver) => {
            let mark = dims.marks().find(|m| m.field().is_some_and(|node| node.id == driver.id)).map(|m| m.measurement.id.clone());
            if let Some(id) = mark {
                dims.activate(&id);
            }
            let row = by_field.get(&driver.id)?;
            app.set_status(format!("{} = {}", row.name, row.expression), false);
            Some(Route::Revealed)
        }
    }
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
