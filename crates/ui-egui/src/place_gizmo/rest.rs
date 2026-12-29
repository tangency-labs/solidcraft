//! Rest owns the placement draft. The shared viewport resolves and presents
//! Surface, Turn and Span, and EditSession owns their capture and rollback.

use std::{collections::BTreeSet, fmt::Write as _, sync::Arc};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_engine::{Sel, doc::expr::Kind as ValueKind};
use solidcraft_manipulation::{
    Snap,
    surface::{Face, Scene},
};
use solidcraft_ui_intent::{
    Action, ActionRef, Availability, Cardinality, ChoiceOption, CommitPolicy, GroupPurpose, Hints, InstanceEpoch, MessageId, Node, NodeId, NodeKind,
    Text, UiAction, ValueData, ValueNode, ValueType,
    manipulation::{Binding, Datum, Frame, ManipulationSet, Motion, Operation, TurnDomain, surface},
};

use super::{
    PlaceSource, Spec, Turn, angle_of, axes, circle, dir_at, len,
    placement::{self, Controls, Provider, Tool},
    pt, pulled, rect, vec3_of,
};
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    dialogs_plastic::Pl,
};

pub(super) const PROVIDER: Provider = Provider {
    describe: |app, d, revision| {
        if !enabled(app, d) {
            return None;
        }
        Some(Box::new(Description::new(app, d, &Draft::read(d)?, revision)?))
    },
    pick,
};

const MODULE: &str = "rest";
const POSITION: &str = "rest/position";
pub(crate) const ATTACHMENT: &str = "rest_sketch_attachment";
const ROTATE: &str = "rest/rotate";
const HEIGHT: &str = "rest/height";
const MIN_HEIGHT: f64 = 0.01;
const STEP_DEG: f64 = 5.0;

pub(super) fn enabled(app: &SolveApp, dialog: &Dialog) -> bool {
    super::on(app) && matches!(dialog.kind, Kind::Plastic(Pl::Rest { .. }))
}

/// Validate an explicit face pick through the same recipe as a spatial
/// placement. A named attachment is retained only on a valid new support.
fn pick(app: &SolveApp, d: &mut Dialog, selected: &Sel, input: usize) -> bool {
    if input != 0 || !matches!(d.kind, Kind::Plastic(Pl::Rest { .. })) {
        return false;
    }
    let Sel::Face { body, index, point } = selected else { return false };
    let Some(mut draft) = Draft::read(d) else { return false };
    if draft.attachment.is_none() && !enabled(app, d) {
        return false;
    }
    let attached = draft.attachment.is_some();
    let candidate = Description::new(app, d, &draft, 0).and_then(|description| {
        let support = description
            .bodies
            .iter()
            .zip(&description.controls.scene.faces)
            .position(|(name, face)| name == body && face.as_ref().is_some_and(|face| face.index == *index))?;
        let point_mm = match &draft.attachment {
            Some(id) => attachment_point(app, id)?,
            None => (*point).into(),
        };
        let location = surface::Location { support: u16::try_from(support).ok()?, point_mm, attachment: draft.attachment.clone() };
        description.place(app, &mut draft, &location).ok()?;
        Some(draft)
    });
    if let Some(draft) = candidate {
        d.pick(&app.session, draft.position.clone());
        draft.write(d);
        true
    } else if attached {
        d.refuse(app, solidcraft_ui_text::tr_label("pick a planar face").to_owned());
        true
    } else {
        false
    }
}

// Keep the panel and legacy placement path when a shared Surface cannot
// be presented, for example if the current support has no exact face.
pub(super) static LEGACY: Spec = Spec {
    name: "rest",
    serves: |app, d| enabled(app, d) && !placement::position_available(app, d),
    snap_commands: &["plastic.rest"],
    move_tip: "Drag to move the rest across the model. It snaps to sketch points on the face.",
    many: false,
    place: PlaceSource::Own {
        places: |app, d| super::one(super::input_frame(app, d, 0)),
        move_to: |app, d, hits, _| {
            if d.extra.contains_key(ATTACHMENT) {
                return super::face_pick(d, &app.session, hits).is_some_and(|sel| pick(app, d, &sel, 0));
            }
            super::input_move(app, d, hits, 0)
        },
    },
    click: None,
    footprint,
    freedom: super::anywhere,
    turn: Some(Turn {
        tip: "Drag to turn the rest in 5° steps. Hold Alt or Ctrl to turn it freely.",
        reach: |app, d| match &d.kind {
            Kind::Plastic(Pl::Rest { round: false, length, .. }) => Some(len(app, length) * 0.5),
            _ => None,
        },
        angle: |_, d, n| angle(d, n),
        set: |_, d, n, raw, free| {
            let angle = pulled(raw.to_degrees(), n, STEP_DEG, free).to_radians();
            d.extra.insert("along".into(), pt(dir_at(n, angle)));
            angle
        },
        readout: None,
    }),
};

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

fn message(id: &str) -> Text {
    Text::Msg { id: MessageId(id.into()), args: Default::default() }
}

fn value(path: &str, label: &str, ty: ValueType, value: ValueData, revision: u64) -> Option<Node> {
    node(
        path,
        NodeKind::Value(ValueNode {
            label: Some(message(label)),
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

fn attachment_point(app: &SolveApp, id: &NodeId) -> Option<[f64; 3]> {
    let (sketch, point) = surface::sketch_point_reference(id)?;
    let world = crate::open_meshing::session_world(&app.session);
    solidcraft_engine::doc::construct::sketch_point_position(&world, sketch, point).map(Into::into)
}

#[derive(Clone, PartialEq)]
struct Draft {
    position: Sel,
    height: String,
    along: Option<Value>,
    direction: Option<Value>,
    attachment: Option<NodeId>,
}

impl Draft {
    fn read(d: &Dialog) -> Option<Self> {
        let Kind::Plastic(Pl::Rest { height, .. }) = &d.kind else { return None };
        let position = d.inputs.first()?.items.first()?.clone();
        Some(Self {
            position,
            height: height.clone(),
            along: d.extra.get("along").cloned(),
            direction: d.extra.get("direction").cloned(),
            attachment: d.extra.get(ATTACHMENT).and_then(Value::as_str).and_then(|id| NodeId::new(id).ok()),
        })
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
        if let Some(attachment) = &self.attachment {
            d.extra.insert(ATTACHMENT.into(), Value::String(attachment.to_string()));
        } else {
            d.extra.remove(ATTACHMENT);
        }
        d.error = None;
    }
}

struct Description {
    controls: Controls,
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
        let first = supports.first()?;
        let support = first.face.support.clone();
        let tolerance = solidcraft_kernel::query::Query::of(&first.face.body).tolerance();
        let attachment = draft.attachment.as_ref().and_then(|id| {
            let at = attachment_point(app, id)?;
            (cad_geom::vector::box_far_distance(at, at, (*point).into()) <= tolerance).then(|| (id.clone(), at))
        });
        let height = crate::length_input::eval(&app.session.doc, &draft.height, ValueKind::Length).ok().filter(|n| *n >= MIN_HEIGHT && n.is_finite());
        let heading = (!round).then(|| angle(d, normal));
        let instance = InstanceEpoch { module: MODULE.into(), instance: d.opened };
        let recipe = surface::Recipe {
            version: surface::VERSION,
            revision: surface::Revision { instance: instance.clone(), draft: revision, model: app.session.revision },
            support: support.clone(),
            attachment: attachment.as_ref().map(|(id, _)| id.clone()),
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
            "ui.properties.position",
            ValueType::Choice { options, cardinality: Cardinality::One },
            ValueData::Choice(vec!["0".into()]),
            revision,
        )?];
        let mut bindings = Vec::new();
        for ((id, label), coordinate) in
            surface.binding.coordinates.iter().zip(["forms.prototype.x", "forms.prototype.y", "forms.prototype.z"]).zip(<[f64; 3]>::from(*point))
        {
            fields.push(value(id.as_str(), label, ValueType::Length, ValueData::Length(coordinate), revision)?);
            bindings.push(Binding::length(id.clone()));
        }
        let [accept, cancel] = surface.binding.actions(revision).ok()?;
        let dismiss = UiAction::Dismiss { node: cancel.clone() };
        for (id, label, action) in [(accept, "ui.heading_ok", UiAction::ApplyPreset), (cancel, "ui.cancel", dismiss)] {
            fields.push(Node {
                id,
                kind: NodeKind::Action(Action {
                    label: message(label),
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
            fields.push(value(field.as_str(), "ui.angle", ValueType::Angle, ValueData::Angle(heading), revision)?);
            bindings.push(Binding::angle(field.clone()));
            operations.push(Operation {
                id: NodeId::new(ROTATE).ok()?,
                datum: datum.clone(),
                motion: Motion::Turn { angle: field, axis: normal.into(), domain: TurnDomain::Orientation },
            });
        }
        if let Some(height) = height {
            let field = NodeId::new("rest/height_mm").ok()?;
            fields.push(value(field.as_str(), "ui.height", ValueType::Length, ValueData::Length(height), revision)?);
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
            attachment,
            heading: heading.map(surface::Heading::Radians),
            span_mm: height,
        });
        let initial = surface::Location { support: 0, point_mm: (*point).into(), attachment: surface.recipe.attachment.clone() };
        let controls = Controls {
            instance,
            canvas,
            scene,
            surface,
            initial,
            position: POSITION,
            turn: heading.map(|_| placement::Turn { operation: ROTATE, field: "rest/along", zero: axes(normal).0.into() }),
            span: height.map(|_| placement::Span { operation: HEIGHT, field: "rest/height_mm", replaces_primary: true }),
        };
        Some(Self { controls, bodies, normal, point: *point, along: dir_at(normal, heading.unwrap_or(0.0)), round })
    }

    fn reduce(
        &self,
        app: &SolveApp,
        draft: &mut Draft,
        writes: &[(NodeId, ValueData)],
        location: Option<&surface::Location>,
        drag: Option<(bool, f64)>,
    ) -> Result<(), String> {
        if let Some(location) = location {
            return self.place(app, draft, location);
        }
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
            _ => return Err("invalid Rest edit".into()),
        }
        Ok(())
    }

    fn place(&self, app: &SolveApp, draft: &mut Draft, candidate: &surface::Location) -> Result<(), String> {
        if app.session.revision != self.controls.scene.revision.model {
            return Err("stale Rest model".into());
        }
        let offset = usize::from(candidate.support);
        let body = self.bodies.get(offset).ok_or("missing Rest body")?;
        let face = self.controls.scene.faces.get(offset).and_then(Option::as_ref).ok_or("missing Rest face")?;
        let world = crate::open_meshing::session_world(&app.session);
        let current = world.body(body).ok_or("stale Rest body")?;
        let names = solidcraft_engine::doc::naming::face_names(current);
        let current_face = names.get(face.index).and_then(|name| model_id("model/face/", name));
        if current_face.as_ref() != Some(&face.support.face) || model_id("model/body/", &current.name).as_ref() != Some(&face.support.occurrence) {
            return Err("stale Rest support".into());
        }
        let tangent = (!self.round).then_some((self.point.into(), self.along.into()));
        let (placed, along) =
            self.controls.scene.placement(&self.controls.surface, candidate, tangent, |id| attachment_point(app, id)).map_err(|e| e.to_string())?;
        draft.position = Sel::Face { body: body.clone(), index: face.index, point: placed.point_mm.into() };
        draft.attachment = placed.attachment;
        // The command's point alone is ambiguous at a shared edge.
        draft.direction = Some(pt(placed.normal.into()));
        if !self.round && (candidate.support != 0 || draft.along.is_some()) {
            draft.along = along.map(|along| pt(along.into()));
        }
        Ok(())
    }
}

impl Tool for Description {
    fn controls(&self) -> &Controls {
        &self.controls
    }

    fn matches(&self, app: &SolveApp, d: &Dialog) -> bool {
        enabled(app, d) && matches!(d.kind, Kind::Plastic(Pl::Rest { round, .. }) if round == self.round)
    }

    fn same_draft(&self, a: &Dialog, b: &Dialog) -> bool {
        Draft::read(a) == Draft::read(b)
    }

    fn copy_draft(&self, from: &Dialog, to: &mut Dialog) {
        if let Some(draft) = Draft::read(from) {
            draft.write(to);
        }
    }

    fn reduce(
        &self,
        app: &SolveApp,
        dialog: &mut Dialog,
        writes: &[(NodeId, ValueData)],
        location: Option<&surface::Location>,
        drag: Option<(bool, f64)>,
    ) -> Result<(), String> {
        let mut draft = Draft::read(dialog).ok_or("missing Rest draft")?;
        self.reduce(app, &mut draft, writes, location, drag)?;
        draft.write(dialog);
        Ok(())
    }

    fn reading(&self, app: &SolveApp, dialog: &Dialog, operation: &str) -> Option<String> {
        let Sel::Face { body, index, point } = dialog.inputs.first()?.items.first()? else { return None };
        let length = |n| crate::canvas::format_len(&app.session.doc, n);
        match operation {
            POSITION => Some([point.x, point.y, point.z].map(length).join(", ")),
            HEIGHT => {
                let Kind::Plastic(Pl::Rest { height, .. }) = &dialog.kind else { return None };
                crate::length_input::eval(&app.session.doc, height, ValueKind::Length).ok().map(length)
            }
            ROTATE if !self.round => {
                let (_, normal) = crate::dialogs::planar_face(&app.session, body, *index)?;
                Some(format!("{:.1}°", angle(dialog, normal).to_degrees()))
            }
            _ => None,
        }
    }

    fn footprint(&self, app: &SolveApp, dialog: &Dialog) -> Vec<Vec3> {
        let Some(Sel::Face { body, index, point }) = dialog.inputs.first().and_then(|input| input.items.first()) else { return vec![] };
        let Some((_, normal)) = crate::dialogs::planar_face(&app.session, body, *index) else { return vec![] };
        footprint(app, dialog, *point, normal)
    }
}

#[cfg(test)]
#[path = "rest_tests.rs"]
mod tests;
